//! The fuzz target `passphrase_record`. The rules it checks are those of
//! `firecraft_testkit::fuzzing::passphrase_record`.

#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let _ = firecraft_testkit::fuzzing::passphrase_record(data);
});
