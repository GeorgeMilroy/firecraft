//! The fuzz target `gcloud_output`. The rules it checks are those of
//! `firecraft_testkit::fuzzing::gcloud_output`.

#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let _ = firecraft_testkit::fuzzing::gcloud_output(data);
});
