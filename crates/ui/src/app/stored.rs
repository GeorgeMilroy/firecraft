//! What the interface says about the local store's state (LOC-016, LOC-023, ARC-045): the
//! banner above the workspace, the same facts in Settings → Data, the sentence that says the
//! settings last for the session, and the reason a change was refused.
//!
//! Nothing here changes the store. **Try again** is the one way back from a state that a
//! retry can mend ([`super::screens::Screens::try_store_again`]); **Erase all data** is never
//! offered here: Settings → Data offers it as an action of its own.

use egui::Ui;
use firecraft_engine::{STORE_UNAVAILABLE, StoreState};
use firecraft_i18n::tr;
use firecraft_model::Error;
use firecraft_ports::PlatformKind;

use super::view;
use crate::components::Button;
use crate::components::chip::Status;
use crate::components::feedback;
use crate::tokens::space;
use crate::wire;

/// What the interface says about a state of the store: how serious it is, what it says, and
/// whether trying again is offered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Notice {
    pub status: Status,
    pub message: String,
    pub retry: bool,
}

/// The notice of `state`, or `None` for a state that needs none: no store at all, a store not
/// opened yet, being opened, or open for writing.
pub(crate) fn notice(state: &StoreState) -> Option<Notice> {
    let notice = match state {
        StoreState::Absent
        | StoreState::Closed
        | StoreState::Opening
        | StoreState::Ready { .. } => return None,
        StoreState::KeyUnreadable { error } => Notice {
            status: Status::Danger,
            message: tr!(
                "Your saved data cannot be read: {cause}. Nothing was changed. There is no way \
                 to read it without that key.",
                cause = key_cause(error)
            ),
            retry: true,
        },
        StoreState::Refused { error } => Notice {
            status: Status::Danger,
            message: refused(error),
            retry: false,
        },
        StoreState::HeldElsewhere => Notice {
            status: Status::Warning,
            message: tr!(
                "Another FireCraft is using your saved data, so this window changes nothing \
                 saved: what you change here lasts until it closes. Close the other FireCraft, \
                 then try again."
            ),
            retry: true,
        },
        StoreState::ReadOnly { reason } => Notice {
            status: Status::Warning,
            message: tr!(
                "Your saved data can be read but not changed: {reason}. Every change to it is \
                 refused.",
                reason = read_only(reason)
            ),
            retry: false,
        },
        StoreState::Failed { error } => Notice {
            status: Status::Danger,
            message: tr!(
                "Your saved data could not be opened: {problem}, code {code}. Nothing was \
                 changed.",
                problem = view::category_name(error.category()).to_lowercase(),
                code = error.code().as_str()
            ),
            retry: true,
        },
    };
    Some(notice)
}

/// Why the saved data cannot be read, as the keychain or the store names it (LOC-016).
fn key_cause(error: &Error) -> String {
    if error.code().as_str() == wire!("store.key.wrong") {
        return tr!(
            "the key on this device does not open it, as happens when it was copied from another \
             computer"
        );
    }
    let cause = error
        .fact(wire!("cause"))
        .and_then(|value| value.as_text())
        .unwrap_or_default();
    if cause == wire!("not_found") {
        tr!("the key that protects it is not in this device's keychain")
    } else if cause == wire!("denied") {
        tr!("the keychain refused FireCraft the key that protects it")
    } else if cause == wire!("locked") {
        tr!("the keychain that holds the key that protects it is locked")
    } else if cause == wire!("timed_out") {
        tr!("the keychain did not answer in time")
    } else {
        tr!(
            "the keychain could not give the key that protects it (code {code})",
            code = error.code().as_str()
        )
    }
}

/// Why the store was refused, that it was left untouched, and what the user can do (LOC-023).
fn refused(error: &Error) -> String {
    if error.code().as_str() == wire!("store.format.newer") {
        tr!(
            "Your saved data was written by a newer version of FireCraft, so this version left it \
             untouched. Use that version, or update this one, to work with it."
        )
    } else {
        tr!(
            "Your saved data is damaged in a way this version cannot read (code {code}), so it \
             was left untouched. A later version may read it; Erase all data in Settings, Data, \
             starts again with nothing saved.",
            code = error.code().as_str()
        )
    }
}

/// Why changes are refused while the store is open to be read.
fn read_only(reason: &Error) -> String {
    if reason.code().as_str() == wire!("store.meta.replacement_blocked") {
        tr!("part of it cannot be read, and writing on would wear out the key that protects it")
    } else {
        tr!("code {code}", code = reason.code().as_str())
    }
}

/// Why the settings last for this session, for the one sentence Settings shows while the store
/// is not open for writing; `None` while it is being opened or is open.
pub(crate) fn session_sentence(state: &StoreState, platform: PlatformKind) -> Option<String> {
    let reason = match state {
        StoreState::Closed | StoreState::Opening | StoreState::Ready { .. } => return None,
        StoreState::Absent => match platform {
            PlatformKind::Web => tr!("FireCraft keeps nothing in this browser"),
            PlatformKind::Desktop => tr!("this copy of FireCraft keeps no saved data"),
        },
        StoreState::KeyUnreadable { .. } => tr!("your saved data cannot be read"),
        StoreState::Refused { .. } => tr!("your saved data was left untouched"),
        StoreState::HeldElsewhere => tr!("another FireCraft is using your saved data"),
        StoreState::ReadOnly { .. } => tr!("your saved data can only be read"),
        StoreState::Failed { .. } => tr!("your saved data could not be opened"),
    };
    Some(tr!(
        "Changes to settings last until FireCraft closes, because {reason}.",
        reason = reason
    ))
}

/// Why the engine refused a change, for the row of the setting.
pub(crate) fn refusal_reason(error: &Error, state: &StoreState) -> String {
    if error.code() == STORE_UNAVAILABLE {
        notice(state).map_or_else(
            || tr!("your saved data is not open."),
            |notice| notice.message,
        )
    } else {
        tr!(
            "{problem}, code {code}.",
            problem = view::category_name(error.category()).to_lowercase(),
            code = error.code().as_str()
        )
    }
}

/// What the user asked of a notice.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Asked {
    pub retry: bool,
    pub open_data: bool,
}

/// Draws the notice of `state` as a banner, with **Try again** where a retry can mend it and,
/// when `point_to_data`, a way to Settings → Data. Draws nothing for a state without a notice.
pub(crate) fn banner(ui: &mut Ui, state: &StoreState, point_to_data: bool) -> Asked {
    let Some(notice) = notice(state) else {
        return Asked::default();
    };
    // A store that failed to open is an error shown: the diagnostics count it (ARC-050).
    if let StoreState::Failed { error } = state {
        view::note(ui.ctx(), error);
    }
    let retry_label = tr!("Try again");
    let retry = feedback::banner(
        ui,
        notice.status,
        &notice.message,
        notice.retry.then_some(retry_label.as_str()),
    );
    let mut asked = Asked {
        retry,
        open_data: false,
    };
    if point_to_data {
        ui.horizontal_wrapped(|ui| {
            asked.open_data = Button::quiet(tr!("Open Settings, Data")).show(ui).clicked();
        });
    }
    ui.add_space(space::S);
    asked
}
