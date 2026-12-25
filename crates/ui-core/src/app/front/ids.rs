//! An ID or a number that is generated on this device for the user to copy or to insert (UX-317).
//! Nothing of it is kept once it is closed.

use std::fmt;

use firecraft_engine::commands::utilities::{
    Generate, GenerateOutput, GenerateParams, Kind, KindInfo, RANGE_INVALID,
};
use firecraft_engine::{Invocation, Invoker};
use firecraft_i18n::tr;
use firecraft_model::Error;

use crate::app::following::ended;
use crate::wire;

/// The name of a kind.
#[must_use]
pub fn name_of(kind: Kind) -> String {
    match kind {
        Kind::UuidV4 => tr!("UUID, version 4"),
        Kind::ShortId => tr!("Short ID of 8 characters"),
        Kind::DocumentId => tr!("Firestore document ID"),
        Kind::Integer => tr!("Integer in a range"),
        Kind::UuidV7 => tr!("UUID, version 7"),
        Kind::NanoId => tr!("NanoID"),
        Kind::Ksuid => tr!("KSUID"),
        Kind::PushId => tr!("Realtime Database push ID"),
    }
}

/// See the module documentation.
pub struct Generating {
    kind: Kind,
    /// The lowest and the highest integer, as they are typed.
    range: [String; 2],
    kinds: Vec<KindInfo>,
    running: Option<Invocation<GenerateOutput>>,
    value: Option<String>,
    problem: Option<String>,
}

/// Without what was generated or typed (SEC-091).
impl fmt::Debug for Generating {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct(wire!("generating"))
            .field(wire!("kind"), &self.kind)
            .finish_non_exhaustive()
    }
}

impl Generating {
    /// Generates one of `kind` at once.
    pub(super) fn new(engine: &Invoker, kind: Kind) -> Self {
        let mut new = Self {
            kind,
            range: [String::from("1"), String::from("100")],
            kinds: Vec::new(),
            running: None,
            value: None,
            problem: None,
        };
        new.generate(engine);
        new
    }

    #[must_use]
    pub const fn kind(&self) -> Kind {
        self.kind
    }

    /// The lowest and the highest integer, as they are typed.
    #[must_use]
    pub const fn range(&self) -> &[String; 2] {
        &self.range
    }

    /// What was generated last, while it is what the choices stand for.
    #[must_use]
    pub fn value(&self) -> Option<&str> {
        self.value.as_deref()
    }

    /// Why nothing was generated.
    #[must_use]
    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    /// Why `kind` cannot be generated.
    #[must_use]
    pub fn why_not(&self, kind: Kind) -> Option<String> {
        let mut kinds = self.kinds.iter();
        let info = kinds.find(|info| info.kind == kind)?;
        info.unavailable
            .map(|_| tr!("Its exact format is not settled in FireCraft yet."))
    }

    pub(super) fn choose(&mut self, engine: &Invoker, kind: Kind) {
        if self.why_not(kind).is_none() {
            self.kind = kind;
            self.generate(engine);
        }
    }

    /// The end `at` of the range was typed: what was drawn from the one before is let go of.
    pub(super) fn set_range(&mut self, at: usize, text: String) {
        if let Some(end) = self.range.get_mut(at)
            && *end != text
        {
            *end = text;
            self.value = None;
            self.running = None;
            self.problem = None;
        }
    }

    pub(super) fn generate(&mut self, engine: &Invoker) {
        self.value = None;
        self.running = None;
        self.problem = None;
        let mut params = GenerateParams {
            kind: Some(self.kind),
            ..GenerateParams::default()
        };
        if self.kind == Kind::Integer {
            let ends = self.range.each_ref().map(|end| end.trim().parse().ok());
            let [Some(min), Some(max)] = ends else {
                self.problem = Some(tr!(
                    "Enter two whole numbers from {lowest} to {highest}.",
                    lowest = i64::MIN,
                    highest = i64::MAX
                ));
                return;
            };
            (params.min, params.max) = (Some(min), Some(max));
        }
        self.running = Some(engine.call::<Generate>(params));
    }

    pub(super) fn follow(&mut self) {
        let Some(result) = self.running.as_mut().and_then(ended) else {
            return;
        };
        self.running = None;
        match result {
            Ok(output) => {
                self.kinds = output.kinds;
                self.value = output.value;
            }
            Err(error) => self.problem = Some(refused(&error)),
        }
    }
}

fn refused(error: &Error) -> String {
    if error.code() == RANGE_INVALID {
        tr!("The lowest number is above the highest.")
    } else {
        tr!(
            "Nothing was generated: {code}. Try again.",
            code = error.code().as_str()
        )
    }
}
