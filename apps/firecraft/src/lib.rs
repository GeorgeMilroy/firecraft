//! What the desktop programs share, whatever draws their window: the log and the crash hook, the
//! command line, the runtime, the engine over the desktop adapters, the store and the network,
//! the reduced-motion setting, what is written on closing, and what `--self-test` checks and
//! decides.
//!
//! Two programs use it while both interfaces exist (ADR-0019): `firecraft`, on egui, which ships,
//! and `firecraft-gpui`, which is built only where its feature is named. This library names no
//! interface toolkit.
//!
//! ## What it sets up
//!
//! - The rotating log of `platform-native` (ARC-080), or the in-memory ring buffer when the log
//!   directory cannot be opened, and the crash hook of `firecraft-ports` writing to it
//!   (SEC-043). After the note is written, the panic continues as usual. The log is closed, so
//!   that what is queued reaches the disk, on every way out: when `main` returns, when a panic
//!   unwinds out of it (a guard), after the crash note of a panic that ends the process (the
//!   crash hook), and before the self-test's watchdog ends it.
//! - A `tokio` runtime with two worker threads for the engine's tasks, so that no command runs on
//!   the interface thread (ARC-040), and the engine with a notify that asks the window for a
//!   repaint, so that the window repaints on engine events and never while idle (ARC-043).
//!
//! ## Exit codes
//!
//! | Code | Meaning |
//! | --- | --- |
//! | 0 | The window was closed, or `--self-test` passed: a frame drawn on the graphics adapter was read back, with the marker and the app's own drawing in it (`result=app_frame_read_back`). |
//! | 1 | The app could not start: the task runtime or the window failed for a reason other than 69. The log says which. |
//! | 2 | The command line is not valid: the log says what was wrong (an unknown argument, or more than one), never the argument itself. |
//! | 10 | `--self-test`: no renderer is attached to the window (`result=no_renderer`). |
//! | 11 | `--self-test`: the frame was not read back from the adapter in time (`result=not_read_back`). |
//! | 12 | `--self-test`: the frame read back lacks the marker (`result=no_marker`). |
//! | 13 | `--self-test`: the frame read back lacks the app's own drawing (`result=no_app_frame`). |
//! | 14 | `--self-test`: no verdict within 60 seconds; the watchdog ended the app (`result=timeout`). |
//! | 15 | `--self-test`: the window closed before the test decided. |
//! | 16 | `--self-test`: a check beyond the renderer failed (`self-test system checks`): the test-kit feature is compiled in, the loopback request, or when asked the store or the keychain round trip. The window is not opened. |
//! | 17 | `--self-test`: this build cannot read a frame back, so nothing it drew was looked at (`result=app_frame_drawn`): `firecraft-gpui` without the feature `gpui-readback`. The window and its renderer were made and frames were laid out; whether the app's own drawing was in them is not known. |
//! | 69 | No window or graphics adapter is available here (`EX_UNAVAILABLE` of BSD's `sysexits.h`): no display, or no adapter that the renderer can use. |
//! | 101 | The app panicked (Rust's code for a panic that ends `main`): the log ends with the crash note (version, platform, place in the source). `firecraft-gpui` on Windows ends with 0xC0000409 instead where the panic comes from inside its event loop, out of which the toolkit cannot unwind; the note is in the log all the same. |
//!
//! ## `--self-test`
//!
//! Starts the app as usual with its window hidden, draws a few frames into it, reads one back from
//! the graphics adapter and checks both a marker painted into it and the app's own drawing (each
//! program's own module says what that proves), and exits with the code of its verdict. Before the
//! window opens it checks the rest of QA-054 (`system_check.rs`): that the test kit is absent (the
//! app's `testkit` feature and the test routing of the desktop adapter and the ports), a request
//! over loopback through the app's own HTTP adapter, and, only when continuous integration asks for
//! them through `FIRECRAFT_SELF_TEST_SYSTEM`, a store of its own in a temporary folder and a
//! keychain round trip on an item of its own (`self-test/v1`). It never opens the user's store and
//! never builds a key protector: it runs against the release build, whose store and keychain item
//! are the user's (LOC-017).
//!
//! ## The store
//!
//! In the window, the engine opens the encrypted store on one of its tasks as the app starts,
//! in the data folder of spec 004 with the device key in the system keychain. A build with the
//! test-only `testkit` feature uses the folder `FIRECRAFT_TEST_DATA_DIR` names instead, and no
//! store without it (see `firecraft_platform_native::store_setup`). The log of such a build goes
//! into that folder too when it is named, and into the usual place when it is not.

pub mod closing;
pub mod command_line;
pub mod frame;
pub mod motion;
pub mod self_test;
pub mod start;
pub mod store;
pub mod system_check;
