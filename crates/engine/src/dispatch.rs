//! The one way from an invocation to a command's body: the caller's rule (ARC-039) and the
//! safety gate (ARC-033) before anything is spawned, then the confirmation (SEC-124) on the
//! command's task, then the body. [`Engine::invoke`](crate::Engine::invoke) and
//! [`Engine::call`](crate::Engine::call) both come here, and a body cannot be reached otherwise:
//! it needs a [`Context`], which only the engine makes.

use std::sync::Arc;

use firecraft_model::{Category, Confirm, Error, ErrorCode, error_code, text};
use firecraft_ports::BoxFuture;

use crate::command::{Command, ConfirmText, Context};
use crate::safety::{self, Caller, Check, Marks};

/// The code of an invocation refused because the confirmation its command requires was not
/// given, or not exactly. The fact `confirm` is the text to give; the command adds the facts of
/// its statement.
pub const CONFIRMATION_REQUIRED: ErrorCode = error_code!("command.confirmation_required");

/// How an invocation is made: by whom, and with which confirmation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Options {
    /// Who invokes the command.
    pub caller: Caller,
    /// The confirmation given: `--confirm <text>` in the CLI, what the user typed or chose in
    /// the interface.
    pub confirm: Option<String>,
}

impl Options {
    /// An invocation by `caller`, with no confirmation.
    #[must_use]
    pub const fn by(caller: Caller) -> Self {
        Self {
            caller,
            confirm: None,
        }
    }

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
        caller: options.caller,
        connection: C::connection(&params),
    };
    safety::admit_caller(&check)?;
    safety::gate(&check, marks)?;
    let context = context.by(options.caller);
    Ok(Box::pin(async move {
        confirmed(&*command, &params, &context, options.confirm.as_deref()).await?;
        command.run(params, context).await
    }))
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
