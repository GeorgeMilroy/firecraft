//! The fuzz target `project_listing`. The rules it checks are those of
//! `firecraft_testkit::fuzzing::project_listing`.

#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let _ = firecraft_testkit::fuzzing::project_listing(data);
});
