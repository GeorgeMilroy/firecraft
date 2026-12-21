//! The one way from an invocation to a command's body: the caller's rule (ARC-039) and the
//! safety gate (ARC-033) before anything is spawned, then the confirmation (SEC-124) on the
//! command's task, then the body. One invocation is judged by the gate on its task instead: a
//! write to a connection the policy does not know, made before the saved connections were read
//! (SEC-050); the task reads them first, and nothing of the command runs before the gate. [`Invoker::invoke`](crate::Invoker::invoke) and
//! [`Invoker::call`](crate::Invoker::call) both come here, and a body cannot be reached otherwise:
//! it needs a [`Context`], which only the engine makes.

use std::sync::Arc;

use firecraft_model::{Category, Confirm, Error, ErrorCode, error_code, text};
use firecraft_ports::BoxFuture;

use crate::command::{Command, ConfirmText, Context};
use crate::safety::{self, Check, Marks};
use crate::spec::StoreNeed;

/// The code of an invocation refused because the confirmation its command requires was not
/// given, or not exactly. The fact `confirm` is the text to give; the command adds the facts of
/// its statement.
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
/// confirms and then runs the body.
pub(crate) fn admit<C: Command>(
    command: Arc<C>,
    params: C::Params,
    context: Context,
    options: Options,
    marks: &Marks,
) -> Result<BoxFuture<'static, Result<C::Output, Error>>, Error> {
    let check = Check {
        meta: &C::META,
        caller: context.caller(),
        connection: C::connection(&params),
        resource: C::resource(&params),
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
        Err(error) => return Err(error),
    };
    Ok(Box::pin(async move {
        if gate_after_reading {
            gate_with_saved_connections::<C>(&params, &context).await?;
        }
        confirmed(&*command, &params, &context, options.confirm.as_deref()).await?;
        command.run(params, context).await
    }))
}

/// The safety gate once the saved connections are read from the store, for an invocation that
/// came before them. A store that cannot be opened, or whose connections cannot be read, ends
/// the invocation with that error: nothing can then be told of the connection, and the user
/// needs the store's reason more than "unknown connection".
async fn gate_with_saved_connections<C: Command>(
    params: &C::Params,
    context: &Context,
) -> Result<(), Error> {
    let local = context.local();
    {
        // Let go before the body, which takes the store itself.
        let mut slot = context.hold(StoreNeed::Open).await?;
        local.read_connections(&mut slot).await?;
    }
    let check = Check {
        meta: &C::META,
        caller: context.caller(),
        connection: C::connection(params),
        resource: C::resource(params),
    };
    safety::gate(&check, &local.net().marks)
}

/// Refuses the invocation unless the confirmation its command asks for was given exactly: always
/// for a command that requires one, and for another command when its parameters call for one.
async fn confirmed<C: Command>(
    command: &C,
    params: &C::Params,
    context: &Context,
    given: Option<&str>,
) -> Result<(), Error> {
    let Some(wanted) = command.confirmation(params, context).await? else {
        if C::META.confirm == Confirm::Required {
            return Err(Error::new(
                Category::Internal,
                error_code!("command.confirmation_undeclared"),
            ));
        }
        return Ok(());
    };
    if given.is_some_and(|given| wanted.text.is(given)) {
        return Ok(());
    }
    let refusal = Error::new(Category::InvalidInput, CONFIRMATION_REQUIRED);
    let mut refusal = match &wanted.text {
        ConfirmText::Fixed(text) => refusal.with_fact(text!("confirm"), *text),
        ConfirmText::ConnectionName(_) => {
            refusal.with_fact(text!("confirm_with"), text!("connection_name"))
        }
        ConfirmText::Typed { kind, .. } => refusal.with_fact(text!("confirm_with"), *kind),
    }
    .with_fact(text!("given"), given.is_some());
    for (name, value) in wanted.facts {
        refusal = refusal.with_fact(name, value);
    }
    Err(refusal)
}
