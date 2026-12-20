//! The fuzz target `egress_url`. The rules it checks are those of
//! `firecraft_testkit::fuzzing::egress_url`.

#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let _ = firecraft_testkit::fuzzing::egress_url(data);
});
