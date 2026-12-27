//! Giving a connection that has no Google account any more the one the user chose for it, with
//! `connections.set_credential` (LOC-041, CON-101, CON-106).
//!
//! A connection comes to need one when its account was signed out without it, or when it was
//! imported. Nothing gives it one by itself: signing an account in, the same one included, leaves
//! every such connection as it is. The account is tested with the connection's own project before
//! it is kept, since a connection that the account cannot reach would only fail later. When it is
//! not kept, the answer has what each service said, as that of adding a project does (CON-103).

use firecraft_auth::pasted::CredentialPrincipal;
use firecraft_auth::token_info::Principal as AccountPrincipal;
use firecraft_model::{Category, Error};
use firecraft_store::records::{ConnectionRecord, CredentialRecord, Method, RecordId};

use super::edit::{NotGiven, SetCredentialOutput, judged};
use super::{meant, open, run_test, shown, usable};
use crate::command::Context;
use crate::commands::google::announce_account;
use crate::connections::google::{AccountSources, NEXT_SUPPLY_CLIENT, NO_SUCH_ACCOUNT, next_of};
use crate::connections::view::{
    HAS_CREDENTIAL, LastTest, NOT_READY, Outcome, TestReport, WRONG_KIND, record_access,
};
use crate::connections::{Held, Holding, Net};
use crate::firestore::writes::connection_changed;
use crate::given::LeadsTo;
use crate::local::Slot;

/// Refuses a connection that can be given no account: one of another kind, or one that has its
/// account.
pub(super) fn needs_one(held: &Held) -> Result<(), Error> {
    if held.record.method != Method::GoogleSignIn {
        return Err(Error::new(Category::InvalidInput, WRONG_KIND));
    }
    match held.holding {
        Holding::Missing => Ok(()),
        _ => Err(Error::new(Category::Conflict, HAS_CREDENTIAL)),
    }
}

/// The sign-in of the account `account`, unless it is being signed out.
pub(super) async fn sign_in(
    context: &Context,
    slot: &mut Slot,
    account: &RecordId,
) -> Result<CredentialRecord, Error> {
    context.local().net().google.may_use(Some(account))?;
    let (store, keeper, _) = slot.connections()?;
    match keeper.credential(store, account).await? {
        Some(found @ CredentialRecord::GoogleSignIn(_)) => Ok(found),
        _ => Err(Error::new(Category::NotFound, NO_SUCH_ACCOUNT)),
    }
}

/// The address of the account of `credential`, when it is known.
fn address(credential: &CredentialRecord) -> Option<String> {
    match credential {
        CredentialRecord::GoogleSignIn(sign_in) => {
            (!sign_in.email.is_empty()).then(|| sign_in.email.clone())
        }
        _ => None,
    }
}

/// Whose `credential` is, for the comparison of CON-101.
pub(super) fn principal(credential: &CredentialRecord) -> CredentialPrincipal {
    CredentialPrincipal::Gcloud(
        address(credential).map_or(AccountPrincipal::Unknown, AccountPrincipal::Known),
    )
}

/// `record` with the account `account`, and all else as it is.
fn with_account(
    record: &ConnectionRecord,
    account: &RecordId,
    credential: &CredentialRecord,
) -> ConnectionRecord {
    let mut record = record.clone();
    record.credential = Some(account.clone());
    record.principal = address(credential);
    record.principal_label = None;
    record
}

/// What a connection is tested as before it is saved, under an ID of its own: it leaves nothing
/// behind, also when the test is given up.
struct Tried<'a> {
    net: &'a Net,
    record: ConnectionRecord,
}

impl Drop for Tried<'_> {
    fn drop(&mut self) {
        self.net.detach(&self.record.id);
    }
}

/// Tests the project of `record` with the account of `credential`: what the test found, and what the
/// account itself needs when no token could be had for it (CON-130).
async fn tested(
    context: &Context,
    record: &ConnectionRecord,
    credential: &CredentialRecord,
) -> Result<(LastTest, Option<Error>), Error> {
    let net = context.local().net();
    let random = context.local().random()?;
    let mut tried = Tried {
        net,
        record: record.clone(),
    };
    tried.record.id = RecordId::new(&*random)?;
    if !usable(net.attach(&tried.record, Some(credential))) {
        return Err(Error::new(Category::InvalidInput, NOT_READY));
    }
    let test = run_test(net, &tried.record, false).await?;
    // Read before the entry goes: only the driver tells a refused renewal from no answer.
    let access = record_access(&tried.record);
    let attention = net.needs_attention(&tried.record.id, access);
    let at = net.clock.now_utc();
    Ok((LastTest { at, test }, attention))
}

/// Whether a service answered in `test`, which it does only to a request with a token.
fn had_token(test: &TestReport) -> bool {
    test.services.iter().any(|service| {
        matches!(
            service.outcome,
            Outcome::Reachable | Outcome::ListingWorksDataUnknown | Outcome::Refused
        )
    })
}

/// Tells the account and its connections, as they were when the test began, what the test learned
/// of the account itself. The entry of the test goes with it, and only the account's own is what
/// Home and its connections show, with the step it needs (CON-130, CON-133).
fn say_of_account(
    context: &Context,
    account: &RecordId,
    sources: AccountSources,
    test: &TestReport,
    attention: Option<&Error>,
) {
    let told = match attention {
        Some(error) => Err(error),
        None if had_token(test) => Ok(()),
        None => return,
    };
    let changed = context.local().net().account_told(sources, told);
    if changed.is_empty() {
        return;
    }
    announce_account(context, account);
    context.local().changed(|changes| {
        let connections = changed.iter().filter(|id| *id != account);
        let connections = connections.map(|id| id.as_str().to_owned());
        changes.connections.changed.extend(connections);
    });
}

/// Why the account of `test` is not kept: Google does not know the project for it, the account needs
/// its user first, as `attention` says, or none of the project's services let it in.
fn refusal(test: &TestReport, attention: Option<&Error>) -> Option<NotGiven> {
    let found = |wanted: &[Outcome]| {
        let mut services = test.services.iter();
        services.any(|service| wanted.contains(&service.outcome))
    };
    if found(&[Outcome::Reachable, Outcome::ListingWorksDataUnknown]) {
        None
    } else if test.project_unknown {
        Some(NotGiven::ProjectUnknown)
    } else if let Some(next) = attention.and_then(next_of) {
        Some(if next == NEXT_SUPPLY_CLIENT.as_str() {
            NotGiven::ClientRefused
        } else {
            NotGiven::SignInEnded
        })
    } else if found(&[Outcome::Refused]) {
        Some(NotGiven::Refused)
    } else if found(&[Outcome::Failed]) {
        // No usable answer, or no token for a reason that may pass.
        Some(NotGiven::Failed)
    } else {
        Some(NotGiven::NotGranted)
    }
}

/// Gives the connection `id` the account `account`. The store is let go while the account is
/// tested: the connection and the account are judged again before anything is written.
pub(super) async fn give(
    context: &Context,
    id: &RecordId,
    account: &RecordId,
) -> Result<SetCredentialOutput, Error> {
    let net = context.local().net();
    super::network(net)?;
    let (asked, credential, sources) = {
        let mut slot = open(context).await?;
        let held = meant(context, &mut slot, id)?;
        needs_one(&held)?;
        let credential = sign_in(context, &mut slot, account).await?;
        let (_, _, book) = slot.connections()?;
        let sources = net.account_sources(account, book.users_of(account));
        (held.record, credential, sources)
    };
    let tested = tested(
        context,
        &with_account(&asked, account, &credential),
        &credential,
    )
    .await;
    let (tested, attention) = tested?;
    say_of_account(context, account, sources, &tested.test, attention.as_ref());

    let mut slot = open(context).await?;
    let held = meant(context, &mut slot, id)?;
    needs_one(&held)?;
    // What was tested is the project it led to then, with the quota project it had.
    if LeadsTo::of_record(&held.record) != LeadsTo::of_record(&asked)
        || held.record.user_project != asked.user_project
    {
        return Err(connection_changed());
    }
    let credential = sign_in(context, &mut slot, account).await?;
    if let Some(reason) = refusal(&tested.test, attention.as_ref()) {
        return Ok(SetCredentialOutput {
            connection: shown(context, &held),
            kept_for_unreadable: false,
            old_key: None,
            not_given: Some(reason),
            test: Some(tested.test),
        });
    }
    judged(context, &held.record, &principal(&credential), None)?;
    let mut record = with_account(&held.record, account, &credential);
    // The test just run used the credential: saved with the connection at once (SEC-009).
    record.last_used = Some(tested.at.millis_since_epoch());
    let (store, keeper, book) = slot.connections()?;
    keeper.save(store, id, record.clone(), None).await?;
    let holding = net.replace(&record, Some(&credential));
    net.uses.written(id, tested.at);
    let held = Held {
        record,
        holding,
        project_gone: false,
        last_used: Some(tested.at),
        last_test: Some(tested.clone()),
    };
    let view = shown(context, &held);
    book.entries.insert(id.clone(), held);
    drop(slot);
    context.local().changed(|changes| {
        changes.connections.changed.insert(id.as_str().to_owned());
    });
    announce_account(context, account);
    Ok(SetCredentialOutput {
        connection: view,
        kept_for_unreadable: false,
        old_key: None,
        not_given: None,
        test: Some(tested.test),
    })
}
