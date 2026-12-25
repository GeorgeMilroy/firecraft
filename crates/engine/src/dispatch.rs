//! The one way from an invocation to a command's body: the caller's rule (ARC-039) and the
//! safety gate (ARC-033) before anything is spawned, then the confirmation (SEC-124) on the
//! command's task, then the body. One invocation is judged by the gate on its task instead: a
//! write to a connection the policy does not know, made before the saved connections were read
//! (SEC-050); the task reads them first, and nothing of the command runs before the gate. [`Invoker::invoke`](crate::Invoker::invoke) and
//! [`Invoker::call`](crate::Invoker::call) both come here, and a body cannot be reached otherwise:
//! it needs a [`Context`], which only the engine makes.

use std::sync::Arc;

use firecraft_model::{Category, Confirm, Error, ErrorCode, FactItem, error_code, text};
use firecraft_ports::BoxFuture;

use crate::command::{Command, ConfirmText, Confirmation, Context};
use crate::given::{Given, StatedChange};
use crate::safety::{self, Check, Marks};
use crate::spec::StoreNeed;

/// The code of an invocation refused because the confirmation its command requires was not
/// given, or not exactly. The facts `confirm` and `confirm_with` are two lists of what to give
/// (SEC-059); the command adds the facts of its statement.
pub const CONFIRMATION_REQUIRED: ErrorCode = error_code!("command.confirmation_required");

/// How an invocation is made: with which confirmation. Who makes it is said once, by the
/// [`Invoker`](crate::Invoker) it goes through.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Options {
    /// The confirmation given: `--confirm <text>` in the CLI, what the user typed or chose in
    /// the interface.
    pub confirm: Option<String>,
}

impl Options {
    /// The same, with `text` as the confirmation.
    #[must_use]
    pub fn confirmed(mut self, text: impl Into<String>) -> Self {
        self.confirm = Some(text.into());
        self
    }
}

/// Admits an invocation of `command` with `params`, or refuses it, and returns the work that
/// confirms with what is `given` and then runs the body.
pub(crate) fn admit<C: Command>(
    command: Arc<C>,
    params: C::Params,
    context: Context,
    given: Given,
    marks: &Marks,
) -> Result<BoxFuture<'static, Result<C::Output, Error>>, Error> {
    let context = context.confirmed_with(given);
    let check = Check {
        meta: &C::META,
        caller: context.caller(),
        connection: C::connection(&params),
        resource: C::resource(&params),
        states_place: context.given().states_place(),
    };
    safety::admit_caller(&check)?;
    // A connection the policy does not know is refused here once the saved connections are
    // read, and always in a program without a store. Before they are read (the one command of
    // a CLI run, a command sent while the store is still opening) it may be a saved one, so
    // the work reads them and passes the gate then.
    let gate_after_reading = match safety::gate(&check, marks) {
        Ok(()) => false,
        Err(error)
            if error.code() == safety::UNKNOWN_CONNECTION
                && !marks.saved_read()
                && context.local().has_store() =>
        {
            true
        }
        Err(error) => return Err(unknown_connection::<C>(error, &context)),
    };
    Ok(Box::pin(async move {
        if gate_after_reading {
            gate_with_saved_connections::<C>(&params, &context).await?;
        }
        let items = confirmed(&*command, &params, &context).await?;
        command
            .run(params, context.with_confirmed_items(items))
            .await
    }))
}

/// The safety gate once the saved connections are read from the store, for an invocation that
/// came before them. A store that cannot be opened, or whose connections cannot be read, ends
/// the invocation with that error: nothing can then be told of the connection, and the user
/// needs the store's reason more than "unknown connection". It says so as every change that cannot
/// be logged does ([`safety::LOG_UNAVAILABLE`], ARC-045).
async fn gate_with_saved_connections<C: Command>(
    params: &C::Params,
    context: &Context,
) -> Result<(), Error> {
    let local = context.local();
    {
        // Let go before the body, which takes the store itself.
        let mut slot = context
            .hold(StoreNeed::Open)
            .await
            .map_err(|error| safety::log_unavailable(&error))?;
        local.read_connections(&mut slot).await?;
    }
    let check = Check {
        meta: &C::META,
        caller: context.caller(),
        connection: C::connection(params),
        resource: C::resource(params),
        states_place: context.given().states_place(),
    };
    safety::gate(&check, &local.net().marks)
        .map_err(|error| unknown_connection::<C>(error, context))
}

/// The gate's refusal `error`, where it is of a connection that is not known: the command's own
/// (JOB-140), or, in a program that saves nothing, that no change can be made because none can be
/// logged (SEC-125).
fn unknown_connection<C: Command>(error: Error, context: &Context) -> Error {
    if error.code() != safety::UNKNOWN_CONNECTION {
        return error;
    }
    if !context.local().has_store() {
        return safety::log_unavailable(&crate::local::StoreState::Absent.unavailable());
    }
    C::unknown_connection(error)
}

/// Refuses the invocation unless every confirmation its command asks for was given exactly:
/// always for a command that requires one, and for another command when its parameters call for
/// one or more (SEC-131). Returns the number of items confirmed for a large read, the largest
/// given, when the command asks for one (PRD-015).
///
/// It is judged before the body, which then takes the store itself: a command that can weaken a
/// protection judges again with [`Context::still_confirmed`], under the hold of the store that
/// writes.
async fn confirmed<C: Command>(
    command: &C,
    params: &C::Params,
    context: &Context,
) -> Result<Option<u64>, Error> {
    let wanted = command.confirmations(params, context).await?;
    if wanted.is_empty() && C::META.confirm == Confirm::Required {
        return Err(Error::new(
            Category::Internal,
            error_code!("command.confirmation_undeclared"),
        ));
    }
    let given = context.given();
    let number = wanted
        .iter()
        .flat_map(|wanted| {
            let texts = given.texts().iter();
            texts.filter_map(|given| wanted.text.number(given))
        })
        .max();
    judge(wanted, given)?;
    Ok(number)
}

/// Judges a change about to be written, under the hold of the store that writes it: the
/// confirmations it needs are `wanted`, and `changes` is what it weakens, as the records are now.
/// Refused as unconfirmed when a confirmation is missing, and when the caller said which changes
/// the user was shown and they are not these (SEC-131): every confirmation is then asked again,
/// and the fact `outdated` says why.
pub(crate) fn judge_change(
    wanted: Vec<Confirmation>,
    changes: &[StatedChange],
    given: &Given,
) -> Result<(), Error> {
    if given.shown().is_none_or(|shown| shown == changes) {
        return judge(wanted, given);
    }
    Err(outdated(wanted))
}

/// The refusal of a confirmation given for another state than the one there is now: the
/// confirmations `wanted` are asked again, whatever texts were given.
pub(crate) fn outdated(wanted: Vec<Confirmation>) -> Error {
    refusal(wanted, true).with_fact(text!("outdated"), true)
}

/// Refuses unless the text of every one of `wanted` was given exactly.
fn judge(wanted: Vec<Confirmation>, given: &Given) -> Result<(), Error> {
    let missing: Vec<_> = wanted
        .into_iter()
        .filter(|wanted| !given.texts().iter().any(|given| wanted.text.is(given)))
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    Err(refusal(missing, !given.texts().is_empty()))
}

/// The refusal of an invocation whose confirmations `missing` were not given, in the command's
/// order.
///
/// The facts `confirm` and `confirm_with` are always two lists of one item per confirmation, in
/// the same order (SEC-059): at the place of a text fixed in the source or of a number, `confirm`
/// holds it and `confirm_with` the empty text; at the place of a text met at run time, `confirm`
/// holds the empty text and `confirm_with` names its kind.
pub(crate) fn refusal(missing: Vec<Confirmation>, given: bool) -> Error {
    let empty = FactItem::Static(text!(""));
    let (confirm, confirm_with): (Vec<FactItem>, Vec<FactItem>) = missing
        .iter()
        .map(|wanted| match &wanted.text {
            ConfirmText::Fixed(text) => (FactItem::Static(*text), empty),
            ConfirmText::AtLeast(items) | ConfirmText::Count(items) => {
                (FactItem::Unsigned(*items), empty)
            }
            ConfirmText::ConnectionName(_) => (empty, FactItem::Static(text!("connection_name"))),
            ConfirmText::Typed { kind, .. } => (empty, FactItem::Static(*kind)),
        })
        .unzip();
    let mut refusal = Error::new(Category::InvalidInput, CONFIRMATION_REQUIRED)
        .with_fact(text!("confirm"), confirm)
        .with_fact(text!("confirm_with"), confirm_with)
        .with_fact(text!("given"), given);
    // What several confirmations of one invocation have in common is said once.
    let mut said = Vec::new();
    for fact in missing.into_iter().flat_map(|wanted| wanted.facts) {
        if !said.contains(&fact) {
            said.push(fact);
        }
    }
    for (name, value) in said {
        refusal = refusal.with_fact(name, value);
    }
    refusal
}
