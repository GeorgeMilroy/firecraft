//! The fuzz target `clients_json`. The rules it checks are those of
//! `firecraft_testkit::fuzzing::clients_json`.

#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let _ = firecraft_testkit::fuzzing::clients_json(data);
});
