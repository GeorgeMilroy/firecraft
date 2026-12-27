//! The user's settings (UX-164) and where they are kept.
//!
//! [`Preferences`] holds what the user chose. What the platform reports ([`super::System`]) is
//! combined with it each frame, and the user's choice wins: a motion setting other than
//! "follow the system" is used whatever the system says.
//!
//! The screens only ever read and write through a [`PreferenceStore`]. The app's is the engine
//! ([`super::kept::EngineStore`]): the settings are read with `settings.get` and written with
//! `settings.set`, and while the local store is not open they last for the session, as
//! [`SessionStore`] keeps them.
//!
//! [`Preferences::to_settings`] and [`Preferences::from_settings`] turn the settings into the
//! engine's typed record and back, so that the interface names no setting key itself: each key
//! is the engine's.

use std::sync::Arc;

use firecraft_engine::settings::{
    self, ClockFormat, Display, Panels, Settings, SwitcherGrouping, TimeZone, ToastPosition,
};

use crate::appearance::{Appearance, Density, Motion, ThemeChoice};
use crate::data_views::previews::RecordPreview;
use crate::{tokens, wire};

/// Whether transitions run: as the system asks, or as the user chose (UX-125).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MotionChoice {
    /// Follow the operating system's or browser's reduced-motion preference.
    #[default]
    System,
    /// Transitions run, whatever the system asks.
    Full,
    /// Transitions are removed, whatever the system asks.
    Reduced,
}

impl MotionChoice {
    /// The motion to use, given what the system asks for, or `None` when the platform cannot
    /// tell: following a system that says nothing is full motion.
    #[must_use]
    pub const fn resolve(self, system: Option<Motion>) -> Motion {
        match self {
            Self::System => match system {
                Some(motion) => motion,
                None => Motion::Full,
            },
            Self::Full => Motion::Full,
            Self::Reduced => Motion::Reduced,
        }
    }
}

/// Every setting the interface shows, as the user chose it, and whether first run was left.
#[derive(Clone, Debug, PartialEq)]
pub struct Preferences {
    pub theme: ThemeChoice,
    pub density: Density,
    /// The interface scale, from 0.8 to 2.0 (UX-068); [`Appearance::clamped_scale`] keeps it
    /// in range when it is applied.
    pub scale: f32,
    pub motion: MotionChoice,
    /// The time zone dates and times are shown in (ARC-072, UX-212).
    pub time_zone: TimeZone,
    /// The clock dates and times are shown with (ARC-072, UX-212).
    pub clock: ClockFormat,
    /// What a closed document of a tree shows on its line (UX-209).
    pub record_preview: Arc<RecordPreview>,
    /// How values are shown (UX-212, UX-346, UX-201, UX-204), and the interface's own numbers
    /// (ARC-094).
    pub display: Display,
    /// The side panels as the user left them (UX-002).
    pub panels: Panels,
    /// Whether emulator discovery runs once at start, on desktop (CON-117).
    pub find_emulators_at_start: bool,
    /// The Emulator Hub port discovery asks (CON-118).
    pub emulator_hub_port: u16,
    /// The Emulator UI port discovery asks (CON-118).
    pub emulator_ui_port: u16,
    /// First run was left on this device (UX-165). No row of Settings shows it: leaving first
    /// run sets it, and erasing all data clears it with every other setting.
    pub first_run_completed: bool,
    /// How the connection switcher groups the connections (CON-108).
    pub switcher_grouping: SwitcherGrouping,
    /// Where toasts appear, for how many seconds, and whether successes are told (UX-353).
    pub toast_position: ToastPosition,
    pub toast_seconds: u32,
    pub success_toasts: bool,
    /// Whether the status bar shows what the session cost (PRD-055).
    pub cost_meter: bool,
    /// How many documents a page asks for (FS-009).
    pub page_size: u32,
    /// How many requests expanding everything below a node of a tree sends before it asks (UX-208).
    pub expand_requests: u32,
    /// How many attempts a request gets in all (ARC-052).
    pub retry_attempts: u32,
    /// Above how many documents a read asks before it goes on (PRD-015).
    pub large_read: u32,
    /// Above how many items a write on a Production connection asks first (SEC-052).
    pub production_confirm: u32,
    /// Whether what a change replaces is kept, so that it can be undone (JOB-136).
    pub capture: bool,
    /// How long the query history is kept, in days, and how many queries of each database.
    pub query_history_days: u32,
    pub query_history_items: u32,
    /// How long a name is remembered after it was last seen, in days.
    pub known_names_days: u32,
    /// How many days the usage history goes back.
    pub usage_history_days: u32,
    /// How long the activity log is kept, in days, and how large it may grow, in MiB.
    pub activity_days: u32,
    pub activity_mib: u32,
    /// How many items, and how many MiB of them, one change keeps for Undo (JOB-130).
    pub capture_items: u32,
    pub capture_mib: u32,
    /// The size the saved data is kept under, in MiB (LOC-033).
    pub size_limit: u32,
}

/// The settings the engine gives by their key alone, with the preference that holds each.
type Numbers = [(&'static str, fn(&mut Preferences) -> &mut u32); 11];
const NUMBERS: Numbers = [
    (wire!("safety.production_confirm_items"), |it| {
        &mut it.production_confirm
    }),
    (wire!("network.retry_attempts"), |it| &mut it.retry_attempts),
    (wire!("retention.query_history_days"), |it| {
        &mut it.query_history_days
    }),
    (wire!("retention.query_history_items"), |it| {
        &mut it.query_history_items
    }),
    (wire!("retention.known_names_days"), |it| {
        &mut it.known_names_days
    }),
    (wire!("retention.usage_history_days"), |it| {
        &mut it.usage_history_days
    }),
    (wire!("retention.activity_days"), |it| &mut it.activity_days),
    (wire!("retention.activity_mib"), |it| &mut it.activity_mib),
    (wire!("undo.capture_items"), |it| &mut it.capture_items),
    (wire!("undo.capture_mib"), |it| &mut it.capture_mib),
    (wire!("store.size_limit_mib"), |it| &mut it.size_limit),
];

/// The setting [`Preferences::capture`] holds.
const CAPTURE: &str = wire!("undo.capture");

impl Default for Preferences {
    fn default() -> Self {
        Self::from_settings(&Settings::default())
    }
}

impl Preferences {
    /// The appearance these preferences give on a system that reports `motion` and `pointer`.
    #[must_use]
    pub fn appearance(&self, system: super::System) -> Appearance {
        Appearance {
            theme: self.theme,
            density: self.density,
            scale: self.scale,
            pointer: system.pointer,
            motion: self.motion.resolve(system.motion),
        }
    }
}

impl Preferences {
    /// These preferences written over `kept`, the engine's settings, whose settings this build
    /// does not know stay as they are.
    #[must_use]
    pub fn to_settings(&self, kept: &Settings) -> Settings {
        let mut engine = kept.clone();
        engine.theme = match self.theme {
            ThemeChoice::Light => settings::Theme::Light,
            ThemeChoice::Dark => settings::Theme::Dark,
            ThemeChoice::System => settings::Theme::System,
        };
        engine.density = match self.density {
            Density::Comfortable => settings::Density::Comfortable,
            Density::Compact => settings::Density::Compact,
        };
        engine.scale_percent = scale_percent(self.scale);
        engine.motion = match self.motion {
            MotionChoice::System => settings::Motion::System,
            MotionChoice::Full => settings::Motion::Full,
            MotionChoice::Reduced => settings::Motion::Reduced,
        };
        engine.time_zone = self.time_zone;
        engine.clock = self.clock;
        let shown = RecordPreview::from_kept(&engine.record_preview).unwrap_or_default();
        // One that cannot be shown stays as it is until another is chosen.
        if shown != *self.record_preview {
            engine.record_preview = self.record_preview.as_kept();
        }
        engine.display.clone_from(&self.display);
        engine.panels = self.panels;
        engine.find_emulators_at_start = self.find_emulators_at_start;
        engine.emulator_hub_port = self.emulator_hub_port;
        engine.emulator_ui_port = self.emulator_ui_port;
        engine.first_run_completed = self.first_run_completed;
        engine.switcher_grouping = self.switcher_grouping;
        engine.toast_position = self.toast_position;
        engine.toast_seconds = u8::try_from(self.toast_seconds).unwrap_or(engine.toast_seconds);
        engine.success_toasts = self.success_toasts;
        engine.cost_meter = self.cost_meter;
        engine.firestore_page_size = self.page_size;
        engine.expand_all_requests = self.expand_requests;
        engine.large_read_items = self.large_read;
        let mut own = self.clone();
        // Twice, since a number may fit only beside the new value of one that comes after it.
        for (key, field) in NUMBERS.into_iter().chain(NUMBERS) {
            let number = (*field(&mut own)).into();
            // Set only when it changes, since setting it drops a stored value that does not fit.
            if engine.get(key).is_ok_and(|kept| kept != number) {
                let _ = engine.set(key, &number);
            }
        }
        let capture = self.capture.into();
        if engine.get(CAPTURE).is_ok_and(|kept| kept != capture) {
            let _ = engine.set(CAPTURE, &capture);
        }
        engine
    }

    /// The preferences the engine's settings hold.
    #[must_use]
    pub fn from_settings(engine: &Settings) -> Self {
        let mut preferences = Self {
            theme: match engine.theme {
                settings::Theme::Light => ThemeChoice::Light,
                settings::Theme::Dark => ThemeChoice::Dark,
                settings::Theme::System => ThemeChoice::System,
            },
            density: match engine.density {
                settings::Density::Comfortable => Density::Comfortable,
                settings::Density::Compact => Density::Compact,
            },
            scale: f32::from(engine.scale_percent) / tokens::PERCENT,
            motion: match engine.motion {
                settings::Motion::System => MotionChoice::System,
                settings::Motion::Full => MotionChoice::Full,
                settings::Motion::Reduced => MotionChoice::Reduced,
            },
            time_zone: engine.time_zone,
            clock: engine.clock,
            record_preview: RecordPreview::from_kept(&engine.record_preview)
                .unwrap_or_default()
                .into(),
            display: engine.display.clone(),
            panels: engine.panels,
            find_emulators_at_start: engine.find_emulators_at_start,
            emulator_hub_port: engine.emulator_hub_port,
            emulator_ui_port: engine.emulator_ui_port,
            first_run_completed: engine.first_run_completed,
            switcher_grouping: engine.switcher_grouping,
            toast_position: engine.toast_position,
            toast_seconds: engine.toast_seconds.into(),
            success_toasts: engine.success_toasts,
            cost_meter: engine.cost_meter,
            page_size: engine.firestore_page_size,
            expand_requests: engine.expand_all_requests,
            large_read: engine.large_read_items,
            capture: engine
                .get(CAPTURE)
                .ok()
                .and_then(|value| value.as_bool())
                .unwrap_or_default(),
            production_confirm: 0,
            retry_attempts: 0,
            query_history_days: 0,
            query_history_items: 0,
            known_names_days: 0,
            usage_history_days: 0,
            activity_days: 0,
            activity_mib: 0,
            capture_items: 0,
            capture_mib: 0,
            size_limit: 0,
        };
        for (key, field) in NUMBERS {
            let number = engine.get(key).ok().and_then(|value| value.as_u64());
            if let Some(number) = number.and_then(|number| u32::try_from(number).ok()) {
                *field(&mut preferences) = number;
            }
        }
        preferences
    }
}

/// The interface scale in whole percent, within the engine's range (UX-068).
fn scale_percent(scale: f32) -> u16 {
    let clamped = Appearance {
        scale,
        ..Appearance::default()
    }
    .clamped_scale();
    let percent = (clamped * tokens::PERCENT).round();
    let (low, high) = (
        *settings::SCALE_PERCENT.start(),
        *settings::SCALE_PERCENT.end(),
    );
    // The clamped scale is within the range, so no value is lost; the comparisons keep the
    // conversion total.
    if percent <= f32::from(low) {
        low
    } else if percent >= f32::from(high) {
        high
    } else {
        (low..=high)
            .find(|candidate| f32::from(*candidate) >= percent)
            .unwrap_or(high)
    }
}

/// Where the settings are kept. The screens read and write only through it.
pub trait PreferenceStore {
    /// The settings kept, or the defaults when none are.
    fn load(&self) -> Preferences;
    /// Keeps `preferences`, replacing what was kept.
    fn save(&mut self, preferences: &Preferences);
}

/// Keeps the settings in memory, for the session only (M0).
#[derive(Clone, Debug, Default)]
pub struct SessionStore {
    kept: Option<Preferences>,
}

impl PreferenceStore for SessionStore {
    fn load(&self) -> Preferences {
        self.kept.clone().unwrap_or_default()
    }

    fn save(&mut self, preferences: &Preferences) {
        self.kept = Some(preferences.clone());
    }
}
