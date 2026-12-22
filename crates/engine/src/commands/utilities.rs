//! `utilities.ids.generate` (UX-317): an identifier or a number made from the `Random` port, on
//! the device and without a request. The value is returned and never logged.

use firecraft_i18n::key;
use firecraft_model::firestore::generate_document_id;
use firecraft_model::{Category, Confirm, Effect, Error, ErrorCode, RunsAs, Scope, Undo};
use firecraft_model::{StaticText, error_code, text};
use firecraft_ports::{BoxFuture, Random};
use firecraft_store::records::RecordId;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::command::{Command, Context};
use crate::spec::{CommandMeta, StoreNeed};

/// The code of an integer asked for without both ends of its range, with a lower end above the
/// upper, or of a range given for a kind that has none.
pub const RANGE_INVALID: ErrorCode = error_code!("utilities.ids.range_invalid");
/// The code of a kind this build does not make; the fact `reason` says why.
pub const KIND_UNAVAILABLE: ErrorCode = error_code!("utilities.ids.kind_unavailable");
/// The code of a random source that gave no usable bytes.
const RANDOM_FAILED: ErrorCode = error_code!("utilities.ids.random_failed");

/// The length of a short ID.
const SHORT_LENGTH: usize = 8;

/// What can be generated.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// A UUID version 4.
    UuidV4,
    /// 8 characters of `A`–`Z`, `a`–`z` and `0`–`9`.
    ShortId,
    /// A Firestore-style document ID (FS-080).
    DocumentId,
    /// An integer in an inclusive range.
    Integer,
    /// A UUID version 7: not available yet.
    UuidV7,
    /// A NanoID: not available yet.
    NanoId,
    /// A KSUID: not available yet.
    Ksuid,
    /// A Realtime Database push ID: not available yet.
    PushId,
}

impl Kind {
    /// Every kind, in the order they are offered.
    pub const ALL: [Self; 8] = [
        Self::UuidV4,
        Self::ShortId,
        Self::DocumentId,
        Self::Integer,
        Self::UuidV7,
        Self::NanoId,
        Self::Ksuid,
        Self::PushId,
    ];

    /// Why it cannot be made, if it cannot: its exact format is not recorded yet (KC-149).
    const fn unavailable(self) -> Option<StaticText> {
        match self {
            Self::UuidV4 | Self::ShortId | Self::DocumentId | Self::Integer => None,
            Self::UuidV7 | Self::NanoId | Self::Ksuid | Self::PushId => {
                Some(text!("format_not_settled"))
            }
        }
    }
}

/// `utilities.ids.generate`: `{}` lists the kinds; `{"kind": "uuid_v4"}` makes one;
/// `{"kind": "integer", "min": 1, "max": 6}` draws a number.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GenerateParams {
    /// What to generate.
    #[serde(default)]
    pub kind: Option<Kind>,
    /// The lowest integer, for `integer`.
    #[serde(default)]
    pub min: Option<i64>,
    /// The highest integer, for `integer`.
    #[serde(default)]
    pub max: Option<i64>,
}

/// One kind that can be asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct KindInfo {
    /// The kind.
    pub kind: Kind,
    /// Why it is not available: `format_not_settled`; `null` when it is.
    pub unavailable: Option<&'static str>,
}

/// What `utilities.ids.generate` returns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct GenerateOutput {
    /// The value, as text: an integer as its decimal digits, which a JSON number of this size
    /// would not keep everywhere. `null` when no kind was asked for.
    pub value: Option<String>,
    /// Every kind, with whether it is available.
    pub kinds: Vec<KindInfo>,
}

/// `utilities.ids.generate` (UX-317).
#[derive(Clone, Copy, Debug, Default)]
pub struct Generate;

/// An integer drawn uniformly from `min` to `max`, both included, by rejection sampling.
pub(crate) fn integer(random: &dyn Random, min: i64, max: i64) -> Result<i64, Error> {
    if min > max {
        return Err(Error::new(Category::InvalidInput, RANGE_INVALID));
    }
    // The number of values less one: it fits 64 bits for every range of two signed ones.
    let span = max.abs_diff(min);
    // The bits a value of the span can have: a draw above the span is dropped, less than half.
    let mask = u64::MAX.checked_shr(span.leading_zeros()).unwrap_or(0);
    for _ in 0..128 {
        let mut bytes = [0_u8; 8];
        random.fill(&mut bytes)?;
        let drawn = u64::from_le_bytes(bytes) & mask;
        if drawn <= span {
            return min
                .checked_add_unsigned(drawn)
                .ok_or_else(|| Error::new(Category::Internal, RANDOM_FAILED));
        }
    }
    Err(Error::new(Category::Internal, RANDOM_FAILED))
}

fn generate(random: &dyn Random, params: GenerateParams, kind: Kind) -> Result<String, Error> {
    if let Some(reason) = kind.unavailable() {
        return Err(
            Error::new(Category::Unsupported, KIND_UNAVAILABLE).with_fact(text!("reason"), reason)
        );
    }
    match (kind, params.min, params.max) {
        (Kind::Integer, Some(min), Some(max)) => {
            integer(random, min, max).map(|value| value.to_string())
        }
        (Kind::UuidV4, None, None) => Ok(RecordId::new(random)?.as_str().to_owned()),
        // Every character of a generated document ID is drawn on its own, uniformly, from the
        // same 62: its first eight are a short ID.
        (Kind::ShortId, None, None) => Ok(generate_document_id(|bytes| random.fill(bytes))?
            .chars()
            .take(SHORT_LENGTH)
            .collect()),
        (Kind::DocumentId, None, None) => generate_document_id(|bytes| random.fill(bytes)),
        _ => Err(Error::new(Category::InvalidInput, RANGE_INVALID)),
    }
}

impl Command for Generate {
    type Params = GenerateParams;
    type Output = GenerateOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("utilities.ids.generate"),
        title: key!("Generate an ID"),
        summary: key!("Generates a UUID, a short ID, a document ID or a random integer."),
        effect: Effect::Local,
        external: false,
        scope: Scope::App,
        runs_as: RunsAs::Call,
        undo: Undo::None,
        confirm: Confirm::None,
        interactive_only: false,
        store: StoreNeed::None,
    };

    fn run<'a>(
        &'a self,
        params: GenerateParams,
        context: Context,
    ) -> BoxFuture<'a, Result<GenerateOutput, Error>> {
        Box::pin(async move {
            let value = match params.kind {
                Some(kind) => {
                    let random = context.local().random()?;
                    Some(generate(&*random, params, kind)?)
                }
                None if params.min.is_some() || params.max.is_some() => {
                    return Err(Error::new(Category::InvalidInput, RANGE_INVALID));
                }
                None => None,
            };
            Ok(GenerateOutput {
                value,
                kinds: Kind::ALL
                    .into_iter()
                    .map(|kind| KindInfo {
                        kind,
                        unavailable: kind.unavailable().map(StaticText::as_str),
                    })
                    .collect(),
            })
        })
    }
}
