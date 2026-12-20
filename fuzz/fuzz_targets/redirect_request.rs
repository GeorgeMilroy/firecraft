//! The fuzz target `redirect_request`. The rules it checks are those of
//! `firecraft_testkit::fuzzing::redirect_request`.

#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let _ = firecraft_testkit::fuzzing::redirect_request(data);
});
