//! Whether the operating system asks for reduced motion (UX-125).
//!
//! - **Windows**: `Windows.UI.ViewManagement.UISettings.AnimationsEnabled`, the switch "Animation
//!   effects" of Settings, Accessibility, Visual effects. Reduced motion is asked for when it is
//!   off. `UISettings` is an agile Windows Runtime class that desktop apps may use without a
//!   package or a window, from any thread; each reading activates one and reads the property,
//!   within the process. The first reading loads the class: 3.84 ms and 4.20 ms when measured on
//!   Windows, as long as a whole frame may take (ARC-040), so the desktop app makes it on a thread
//!   of its own. Later readings took at most 13 µs.
//! - **macOS**: `NSWorkspace.accessibilityDisplayShouldReduceMotion`, the switch "Reduce motion"
//!   of System Settings, Accessibility, Display, read from the shared workspace.
//! - **Other systems** (Linux): not read yet; the reading is `None`.
//!
//! Both readings are safe functions of their binding crates, so no `unsafe` is needed here. Each
//! is a property read with no side effect, made on the thread that asks: the desktop app makes
//! the first reading on a thread of its own and the later ones on its interface thread, at most
//! once every two seconds.

use firecraft_model::{Level, Record, text};
use firecraft_ports::Logger;

/// Reads the system's reduced-motion setting, and logs the first reading that fails.
#[derive(Debug)]
pub struct SystemMotion {
    logger: Logger,
    failure_logged: bool,
}

impl SystemMotion {
    /// A reader that logs through `logger`.
    #[must_use]
    pub const fn new(logger: Logger) -> Self {
        Self {
            logger,
            failure_logged: false,
        }
    }

    /// `Some(true)` when the system asks for reduced motion, `Some(false)` when it does not, and
    /// `None` when it cannot be read: on a system this reader does not know, or when the call
    /// fails. A failure is logged the first time only, so that a reading repeated while the app
    /// runs cannot fill the log; a later reading that succeeds is used as usual.
    pub fn reduced(&mut self) -> Option<bool> {
        self.accept(os::reduced())
    }

    /// The reading `reading` gives, logging a failure as [`SystemMotion::reduced`] says.
    fn accept(&mut self, reading: Reading) -> Option<bool> {
        match reading {
            Ok(reduced) => reduced,
            Err(()) => {
                if !self.failure_logged {
                    self.failure_logged = true;
                    self.logger.log(Record::new(
                        Level::Warn,
                        text!("the system's reduced-motion setting could not be read"),
                    ));
                }
                None
            }
        }
    }
}

/// What one reading of the operating system gave: whether it asks for reduced motion, `Ok(None)`
/// on a system that offers no setting this reader knows, or `Err` when the call failed. (A unit
/// error, because the cause is a value of the run time, which the log may not hold.)
type Reading = Result<Option<bool>, ()>;

#[cfg(target_os = "windows")]
mod os {
    use super::Reading;
    use windows::UI::ViewManagement::UISettings;

    pub(super) fn reduced() -> Reading {
        // The binding activates the class through the Windows Runtime; on a thread where COM is
        // not initialized it first joins the process's multithreaded apartment
        // (`CoIncrementMTAUsage`), so the call needs no set-up of its own.
        match UISettings::new().and_then(|settings| settings.AnimationsEnabled()) {
            Ok(animations) => Ok(Some(!animations)),
            Err(_) => Err(()),
        }
    }
}

#[cfg(target_os = "macos")]
mod os {
    use super::Reading;
    use objc2_app_kit::NSWorkspace;

    pub(super) fn reduced() -> Reading {
        // A plain `BOOL` property of the shared workspace, with no error case.
        Ok(Some(
            NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion(),
        ))
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
mod os {
    use super::Reading;

    pub(super) const fn reduced() -> Reading {
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::SystemMotion;
    use firecraft_model::Level;
    use firecraft_ports::Logger;
    use firecraft_ports::fakes::{FakeClock, FakeLogSink};
    use firecraft_testkit::covers;

    fn reader() -> (SystemMotion, Arc<FakeLogSink>) {
        let sink = Arc::new(FakeLogSink::new());
        let logger = Logger::new(sink.clone(), Arc::new(FakeClock::default()));
        (SystemMotion::new(logger), sink)
    }

    #[test]
    fn a_reading_is_passed_on_and_a_failure_reads_as_unknown_and_is_logged_once() {
        covers!("UX-125", "ARC-081");
        let (mut motion, sink) = reader();
        assert_eq!(motion.accept(Ok(Some(true))), Some(true));
        assert_eq!(motion.accept(Ok(Some(false))), Some(false));
        assert_eq!(motion.accept(Ok(None)), None);
        assert!(
            sink.records().is_empty(),
            "a system without the setting is not a fault"
        );

        assert_eq!(motion.accept(Err(())), None);
        assert_eq!(motion.accept(Err(())), None);
        let records = sink.records();
        assert_eq!(records.len(), 1, "{records:?}");
        assert_eq!(records[0].level(), Level::Warn);
        assert_eq!(
            records[0].to_string(),
            "WARN the system's reduced-motion setting could not be read"
        );
        // A later reading that succeeds is used, and logs nothing.
        assert_eq!(motion.accept(Ok(Some(true))), Some(true));
        assert_eq!(sink.records().len(), 1);
    }
}
