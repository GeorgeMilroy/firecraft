//! Giving a connection that has no Google account any more the one the user chose for it, with
//! `connections.set_credential` (LOC-041, CON-101, CON-106).
//!
//! A connection comes to need one when its account was signed out without it, or when it was
//! imported. Nothing gives it one by itself: signing an account in, the same one included, leaves
//! every such connection as it is. The account is tested with the connection's own project before
//! it is kept, since a connection that the account cannot reach would only fail later.

use firecraft_auth::pasted::CredentialPrincipal;
use firecraft_auth::token_info::Principal as AccountPrincipal;
use firecraft_model::{Category, Error, text};
use firecraft_store::records::{ConnectionRecord, CredentialRecord, Method, RecordId};

use super::edit::{SetCredentialOutput, judged};
use super::{meant, open, run_test, shown, usable};
use crate::command::Context;
use crate::commands::google::announce_account;
use crate::connections::google::NO_SUCH_ACCOUNT;
use crate::connections::view::{
    HAS_CREDENTIAL, LastTest, NOT_READY, Outcome, PROJECT_NOT_REACHED, TestReport, WRONG_KIND,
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

/// Tests the project of `record` with the account of `credential`. Fails with
/// [`PROJECT_NOT_REACHED`] when no service of it could be reached.
async fn reached(
    context: &Context,
    record: &ConnectionRecord,
    credential: &CredentialRecord,
) -> Result<LastTest, Error> {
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
    match refusal(&test) {
        Some(refusal) => Err(refusal),
        None => Ok(LastTest {
            at: net.clock.now_utc(),
            test,
        }),
    }
}

/// Why the account of `test` is not kept: Google does not know the project for it, or none of the
/// project's services let it in. The fact `reason` says which (`project_unknown`, `not_granted`,
/// `refused` or `failed`).
fn refusal(test: &TestReport) -> Option<Error> {
    let found = |wanted: &[Outcome]| {
        test.services
            .iter()
            .find(|service| wanted.contains(&service.outcome))
    };
    if found(&[Outcome::Reachable, Outcome::ListingWorksDataUnknown]).is_some() {
        return None;
    }
    let refused = |category, reason| {
        Some(Error::new(category, PROJECT_NOT_REACHED).with_fact(text!("reason"), reason))
    };
    if test.project_unknown {
        return refused(Category::NotFound, text!("project_unknown"));
    }
    if found(&[Outcome::Refused]).is_some() {
        return refused(Category::Permission, text!("refused"));
    }
    if found(&[Outcome::Failed]).is_none() {
        return refused(Category::Permission, text!("not_granted"));
    }
    // No answer at all, or no token: what is wrong is the network or the account.
    let category = found(&[Outcome::Failed]).and_then(|service| service.category);
    let category = Category::ALL
        .into_iter()
        .find(|one| Some(one.as_str()) == category);
    refused(category.unwrap_or(Category::Network), text!("failed"))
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
    let (asked, credential) = {
        let mut slot = open(context).await?;
        let held = meant(context, &mut slot, id)?;
        needs_one(&held)?;
        let credential = sign_in(context, &mut slot, account).await?;
        (held.record, credential)
    };
    let tested = reached(
        context,
        &with_account(&asked, account, &credential),
        &credential,
    )
    .await;
    // The test may have changed the account's state, which its other connections show.
    announce_account(context, account);
    let tested = tested?;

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
    judged(context, &held.record, &principal(&credential), None)?;
    let mut record = with_account(&held.record, account, &credential);
    // The test just run used the credential: saved with the connection at once (SEC-009).
    record.last_used = Some(tested.at.millis_since_epoch());
    let (store, keeper, book) = slot.connections()?;
    keeper.save(store, id, record.clone(), None).await?;
    net.uses.forget(id);
    let holding = net.attach(&record, Some(&credential));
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
        test: Some(tested.test),
    })
}
