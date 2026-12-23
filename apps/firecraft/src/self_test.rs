//! What `--self-test` decides and how it ends, whatever draws the window: the verdicts with their
//! exit codes, the record of one in the log, and the watchdog.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use firecraft_model::{Level, Record, StaticText, text};
use firecraft_ports::Logger;

use crate::command_line::exit;
use crate::frame::Evidence;

/// How long the test may take before the watchdog fails it.
const DEADLINE: Duration = Duration::from_secs(60);

/// The outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// A frame drawn through the renderer was read back, with the marker and the app's own frame
    /// in it.
    Passed,
    /// Not a pass: this build cannot read a frame back, which its toolkit offers in test builds
    /// only. The window and its renderer were made, and frames with the marker were laid out and
    /// painted into the toolkit's own list of what to draw. The adapter was not asked to draw
    /// them, and whether the app's own drawing was among them was not looked at.
    Drawn,
    /// No renderer is attached to the window.
    NoRenderer,
    /// The frame did not come back.
    NotReadBack,
    /// The frame came back without the marker.
    NoMarker,
    /// The frame came back with the marker but without the app's own frame: the app drew
    /// nothing, or not its shell.
    NoAppFrame,
    /// No verdict within [`DEADLINE`]: the watchdog ended the process.
    TimedOut,
}

impl Verdict {
    /// The verdict as text written in the source (ARC-081).
    #[must_use]
    pub const fn name(self) -> StaticText {
        match self {
            Self::Passed => text!("app_frame_read_back"),
            Self::Drawn => text!("app_frame_drawn"),
            Self::NoRenderer => text!("no_renderer"),
            Self::NotReadBack => text!("not_read_back"),
            Self::NoMarker => text!("no_marker"),
            Self::NoAppFrame => text!("no_app_frame"),
            Self::TimedOut => text!("timeout"),
        }
    }

    /// The exit code of the process with this verdict (the table in the crate's documentation).
    #[must_use]
    pub const fn exit_code(self) -> u8 {
        match self {
            Self::Passed => 0,
            Self::NoRenderer => 10,
            Self::NotReadBack => 11,
            Self::NoMarker => 12,
            Self::NoAppFrame => 13,
            Self::TimedOut => 14,
            Self::Drawn => 17,
        }
    }
}

/// The exit code of a self-test that ended with `verdict`, or with none.
#[must_use]
pub fn self_test_code(verdict: Option<Verdict>) -> u8 {
    verdict.map_or(exit::NO_VERDICT, Verdict::exit_code)
}

/// What a verdict rests on: numbers and words written in the source, never data.
#[derive(Clone, Copy, Debug, Default)]
pub struct Seen {
    /// How many frames the app painted.
    pub frames: Option<u32>,
    /// The graphics interface that drew them.
    pub backend: Option<StaticText>,
    /// The kind of adapter, where the renderer tells it.
    pub device: Option<StaticText>,
    pub evidence: Evidence,
}

/// The one verdict of a run.
#[derive(Clone, Debug)]
pub struct Decision {
    verdict: Arc<OnceLock<Verdict>>,
    logger: Logger,
    renderer: StaticText,
}

impl Decision {
    pub(crate) fn new(logger: Logger, renderer: StaticText) -> Self {
        Self {
            verdict: Arc::new(OnceLock::new()),
            logger,
            renderer,
        }
    }

    /// The verdict, once there is one.
    #[must_use]
    pub fn verdict(&self) -> Option<Verdict> {
        self.verdict.get().copied()
    }

    /// Keeps `verdict` and logs it. `false`, and nothing done, when the test had decided: a
    /// verdict the watchdog already set wins.
    pub fn decide(&self, verdict: Verdict, seen: &Seen) -> bool {
        let first = self.verdict.set(verdict).is_ok();
        if first {
            self.logger.log(record(verdict, self.renderer, seen));
        }
        first
    }

    /// Ends the process if no verdict exists after [`DEADLINE`]: logs the verdict `timeout`,
    /// calls `close_log` so that the record reaches the disk, and exits with its code.
    pub(crate) fn watch_deadline(&self, close_log: Box<dyn FnOnce() + Send>) {
        let decision = self.clone();
        // A watchdog that cannot start leaves the test without one; the test still decides.
        let _ = std::thread::Builder::new()
            .name(String::from("firecraft-self-test"))
            .spawn(move || {
                std::thread::sleep(DEADLINE);
                // Setting the verdict decides the race with a test that decides just now.
                if decision.decide(Verdict::TimedOut, &Seen::default()) {
                    close_log();
                    std::process::exit(i32::from(Verdict::TimedOut.exit_code()));
                }
            });
    }
}

/// The record of a verdict: `self-test finished frames=… renderer=… backend=… device=…
/// result=…`, then on a pass the evidence of the app's frame, and on a failure the colour found
/// where the marker should be. Numbers and words written in the source only (ARC-081).
fn record(verdict: Verdict, renderer: StaticText, seen: &Seen) -> Record {
    let evidence = seen.evidence;
    let level = if verdict == Verdict::Passed {
        Level::Info
    } else {
        Level::Error
    };
    let mut record = Record::new(level, text!("self-test finished"));
    if let Some(frames) = seen.frames {
        record = record.with_fact(text!("frames"), u64::from(frames));
    }
    record = record.with_fact(text!("renderer"), renderer);
    if let Some(backend) = seen.backend {
        record = record.with_fact(text!("backend"), backend);
    }
    if let Some(device) = seen.device {
        record = record.with_fact(text!("device"), device);
    }
    if matches!(verdict, Verdict::Passed | Verdict::NoAppFrame) {
        record = record
            .with_fact(text!("canvas_permille"), evidence.canvas_permille)
            .with_fact(
                text!("colours_off_canvas"),
                u64::try_from(evidence.colours).unwrap_or(u64::MAX),
            );
    }
    if let Some(pixel) = evidence.pixel.filter(|_| verdict == Verdict::NoMarker) {
        // The colour that came back instead of the marker.
        let [red, green, blue] = pixel;
        record = record
            .with_fact(text!("red"), u64::from(red))
            .with_fact(text!("green"), u64::from(green))
            .with_fact(text!("blue"), u64::from(blue));
    }
    record.with_fact(text!("result"), verdict.name())
}

#[cfg(test)]
mod tests {
    use super::{Decision, Seen, Verdict, record, self_test_code};
    use crate::command_line::exit;
    use crate::frame::{Evidence, MARKER};
    use firecraft_model::text;
    use firecraft_ports::{Logger, RingBufferSink};
    use firecraft_testkit::covers;
    use std::sync::Arc;

    #[test]
    fn each_verdict_has_its_own_word_and_exit_code() {
        covers!("PRD-002");
        let all = [
            Verdict::Passed,
            Verdict::Drawn,
            Verdict::NoRenderer,
            Verdict::NotReadBack,
            Verdict::NoMarker,
            Verdict::NoAppFrame,
            Verdict::TimedOut,
        ];
        let words: Vec<String> = all.iter().map(|v| v.name().as_str().to_owned()).collect();
        assert_eq!(
            words,
            [
                "app_frame_read_back",
                "app_frame_drawn",
                "no_renderer",
                "not_read_back",
                "no_marker",
                "no_app_frame",
                "timeout"
            ]
        );
        let codes: Vec<u8> = all.iter().map(|v| v.exit_code()).collect();
        assert_eq!(codes, [0, 17, 10, 11, 12, 13, 14]);
        // None of them is a code the app uses for anything else (1, 2, 69, 101).
        assert!(codes.iter().all(|code| ![1, 2, 69, 101].contains(code)));
    }

    #[test]
    fn the_record_names_the_adapter_and_the_evidence_in_words_and_numbers() {
        covers!("PRD-002");
        let evidence = Evidence {
            pixel: Some(MARKER),
            canvas_permille: 612,
            colours: 310,
        };
        let seen = |evidence| Seen {
            frames: Some(6),
            backend: Some(text!("dx12")),
            device: Some(text!("software")),
            evidence,
        };
        let record = |verdict, seen: &Seen| record(verdict, text!("wgpu"), seen).to_string();
        assert_eq!(
            record(Verdict::Passed, &seen(evidence)),
            "INFO self-test finished frames=6 renderer=wgpu backend=dx12 device=software \
             canvas_permille=612 colours_off_canvas=310 result=app_frame_read_back"
        );
        let missing = Evidence {
            pixel: Some([1, 2, 3]),
            ..Evidence::default()
        };
        assert_eq!(
            record(Verdict::NoMarker, &seen(missing)),
            "ERROR self-test finished frames=6 renderer=wgpu backend=dx12 device=software red=1 \
             green=2 blue=3 result=no_marker"
        );
        assert_eq!(
            record(Verdict::TimedOut, &Seen::default()),
            "ERROR self-test finished renderer=wgpu result=timeout"
        );
        // Frames that nobody looked at are no pass and say no more than that, whatever is known.
        assert_eq!(
            record(Verdict::Drawn, &seen(evidence)),
            "ERROR self-test finished frames=6 renderer=wgpu backend=dx12 device=software \
             result=app_frame_drawn"
        );
    }

    #[test]
    fn every_way_the_self_test_ends_has_its_own_exit_code() {
        covers!("PRD-002", "QA-054");
        let codes = [
            self_test_code(Some(Verdict::Passed)),
            self_test_code(Some(Verdict::Drawn)),
            self_test_code(Some(Verdict::NoRenderer)),
            self_test_code(Some(Verdict::NotReadBack)),
            self_test_code(Some(Verdict::NoMarker)),
            self_test_code(Some(Verdict::NoAppFrame)),
            self_test_code(Some(Verdict::TimedOut)),
            self_test_code(None),
        ];
        assert_eq!(codes, [0, 17, 10, 11, 12, 13, 14, 15]);
        // A failed check beyond the renderer (QA-054) has a code of its own too.
        assert_eq!(exit::SYSTEM_CHECK, 16);
        assert!(!codes.contains(&exit::SYSTEM_CHECK));
        // None is a code with another meaning in the table.
        for other in [exit::FAILED, exit::USAGE, exit::UNAVAILABLE, 101] {
            assert!(!codes.contains(&other), "{other}");
        }
    }

    #[test]
    fn the_first_verdict_stands_and_is_the_only_one_logged() {
        covers!("PRD-002");
        let sink = Arc::new(RingBufferSink::default());
        let logger = Logger::new(
            sink.clone(),
            Arc::new(firecraft_platform_native::SystemClock::new()),
        );
        let decision = Decision::new(logger, text!("wgpu"));
        assert_eq!(decision.verdict(), None);
        assert!(decision.decide(Verdict::NoMarker, &Seen::default()));
        assert!(!decision.decide(Verdict::Passed, &Seen::default()));
        assert_eq!(decision.verdict(), Some(Verdict::NoMarker));
        assert_eq!(sink.entries().len(), 1);
    }
}
