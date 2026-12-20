//! The fuzz target `key_file`: a service account key file, carried through the desktop signer's
//! own key parser. The rules it checks are those of `firecraft_testkit::fuzzing::key_file`.

#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let signer = firecraft_platform_native::DesktopSigner::new();
    let _ = firecraft_testkit::fuzzing::key_file(data, &signer);
});
