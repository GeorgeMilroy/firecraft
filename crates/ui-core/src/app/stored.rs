//! What the interface says about the local store's state (LOC-016, LOC-023, ARC-045): the
//! banner above the workspace, the same facts in Settings → Data, the sentence that says the
//! settings last for the session, and the reason a change was refused.
//!
//! Nothing here changes the store. **Try again** is the one way back from a state that a
//! retry can mend (`super::screens::Screens::try_store_again`); **Erase all data** is never
//! offered here: Settings → Data offers it as an action of its own.

use firecraft_engine::{STORE_UNAVAILABLE, StoreState};
use firecraft_i18n::tr;
use firecraft_model::Error;
use firecraft_ports::kv::STORE_CLOSED;
use firecraft_ports::{PlatformKind, vault};

use super::settings::Setting;
use super::view;
use crate::status::Status;
use crate::wire;

/// What the interface says about a state of the store: how serious it is, what it says, and
/// whether trying again is offered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub status: Status,
    pub message: String,
    pub retry: bool,
}

/// The notice of `state`, or `None` for a state that needs none: no store at all, a store not
/// opened yet, being opened, or open for writing.
pub fn notice(state: &StoreState, platform: PlatformKind) -> Option<Notice> {
    let notice = match state {
        StoreState::Absent
        | StoreState::Closed
        | StoreState::Opening
        | StoreState::Ready { .. } => return None,
        // It may be read in a moment, and a removal of the key may be under way: neither that it
        // is lost nor that nothing changes can be said (LOC-062).
        // The same for a first start whose new key the keychain may still be writing.
        StoreState::KeyUnreadable { error } | StoreState::Failed { error } if unanswered(error) => {
            Notice {
                status: Status::Danger,
                message: tr!(
                    "Your saved data cannot be read now: the keychain did not answer in time. \
                     Nothing can be saved until it does. Answer the keychain if it asks something, \
                     then try again. If that does not help, close FireCraft and start it again."
                ),
                retry: true,
            }
        }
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
        // The unlock screen takes the place of everything (SEC-129).
        StoreState::Failed { error } if error.code() == vault::LOCKED => return None,
        StoreState::Failed { error } if error.code() == vault::KEYS_CHANGED => Notice {
            status: Status::Warning,
            message: tr!(
                "Another tab set or removed the passphrase of your saved data, so this tab let go \
                 of it. Reload this tab or try again to open it as it is now."
            ),
            retry: true,
        },
        // Trying again on this page finds it closed too: only loading the page again opens it
        // (LOC-069).
        StoreState::Failed { error } if error.code() == STORE_CLOSED => Notice {
            status: Status::Danger,
            message: tr!(
                "Your saved data was closed in this tab, as happens when the data of this site is \
                 cleared or another tab erases it. Nothing can be saved in this tab any more. \
                 Reload this tab to open what is still there."
            ),
            retry: false,
        },
        StoreState::Failed { error }
            if error.code().as_str() == wire!("store.location_is_link") =>
        {
            Notice {
                status: Status::Danger,
                message: tr!(
                    "Your saved data was not opened: FireCraft's own folder, or a folder or file \
                     in it, is a link to another place or has a second name elsewhere, which \
                     FireCraft does not accept. Nothing was changed. Close FireCraft, put the \
                     folder or file itself where the link is, then start it again."
                ),
                retry: true,
            }
        }
        StoreState::Failed { error }
            if platform == PlatformKind::Web
                && error.code().as_str() == wire!("store.disk_full") =>
        {
            Notice {
                status: Status::Danger,
                message: tr!(
                    "Your saved data could not be opened: {problem}, code {code}. Nothing was \
                     changed. The browser has no space left for this site. Free some space, then \
                     try again.",
                    problem = view::category_name(error.category()).to_lowercase(),
                    code = error.code().as_str()
                ),
                retry: true,
            }
        }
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

/// Whether `error` is that of a keychain that did not answer in time, as the store or the keychain
/// itself says it: what was asked of it may still come to pass (LOC-062).
pub(super) fn unanswered(error: &Error) -> bool {
    let code = error.code().as_str();
    let of_the_key =
        code == wire!("store.key.unavailable") || code == wire!("keys.keychain_unavailable");
    of_the_key && cause_of(error) == wire!("timed_out")
}

/// The notice of a store that another tab has, where it can be taken from that one (ARC-045): what
/// that does to both of them, also to a change that the other one is just sending (SEC-125) and to
/// what it keeps for its session only (SEC-076).
#[must_use]
pub fn take_over_notice() -> Notice {
    Notice {
        status: Status::Warning,
        message: tr!(
            "FireCraft is open in another tab, which uses your saved data, so this tab changes \
             nothing saved. If you take over, this tab saves from then on and the other one saves \
             nothing more: changes that are open there can no longer be saved from there. A change \
             that it is just sending is cancelled, and it is then not known whether it was made. \
             Keys, tokens and sign-ins that it keeps for its session only are dropped."
        ),
        retry: true,
    }
}

/// The cause the keychain or the store names, empty where there is none.
fn cause_of(error: &Error) -> &str {
    error
        .fact(wire!("cause"))
        .and_then(|value| value.as_text())
        .unwrap_or_default()
}

/// Why the saved data cannot be read, as the keychain or the store names it (LOC-016).
fn key_cause(error: &Error) -> String {
    if error.code().as_str() == wire!("store.key.wrong") {
        return tr!(
            "the key on this device does not open it, as happens when it was copied from another \
             computer"
        );
    }
    let cause = cause_of(error);
    if cause == wire!("not_found") {
        tr!("the key that protects it is not in this device's keychain")
    } else if cause == wire!("denied") {
        tr!("the keychain refused FireCraft the key that protects it")
    } else if cause == wire!("locked") {
        tr!("the keychain that holds the key that protects it is locked")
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
pub fn session_sentence(state: &StoreState, platform: PlatformKind) -> Option<String> {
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
        StoreState::Failed { error } if error.code() == STORE_CLOSED => {
            tr!("your saved data was closed in this tab")
        }
        StoreState::Failed { .. } => tr!("your saved data could not be opened"),
    };
    Some(tr!(
        "Changes to settings last until FireCraft closes, because {reason}. The settings that \
         FireCraft reads from your saved data cannot be changed meanwhile.",
        reason = reason
    ))
}

/// Why `setting` cannot be changed now, if so: FireCraft acts by the saved value, so that one
/// changed for the session only would be shown and never followed.
#[must_use]
pub fn why_fixed(setting: Setting, state: &StoreState) -> Option<String> {
    let changes = matches!(
        state,
        StoreState::Closed | StoreState::Opening | StoreState::Ready { .. }
    );
    (setting.acts_once_saved() && !changes).then(|| {
        tr!(
            "This cannot be changed now: FireCraft goes by the saved value, and nothing can be \
             saved."
        )
    })
}

/// Why none of `settings` can be reset now, if so.
#[must_use]
pub fn why_not_reset(settings: &[Setting], state: &StoreState) -> Option<String> {
    let mut reasons = settings.iter().map(|setting| why_fixed(*setting, state));
    let first = reasons.next()??;
    reasons.all(|reason| reason.is_some()).then_some(first)
}

/// Why the engine refused a change, for the row of the setting.
pub fn refusal_reason(error: &Error, state: &StoreState, platform: PlatformKind) -> String {
    if error.code() == STORE_UNAVAILABLE {
        notice(state, platform).map_or_else(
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

#[cfg(test)]
mod tests {
    use firecraft_engine::StoreState;
    use firecraft_model::{Category, Error, error_code};
    use firecraft_testkit::covers;

    use firecraft_ports::PlatformKind::{Desktop, Web};
    use firecraft_ports::kv::store_closed;

    use super::{notice, session_sentence, why_fixed, why_not_reset};
    use crate::app::settings::{Section, Setting};

    #[test]
    fn a_store_closed_behind_the_tab_asks_for_a_reload_and_offers_no_retry() {
        covers!("LOC-069");
        let state = StoreState::Failed {
            error: store_closed(),
        };
        let said = notice(&state, Web).unwrap();
        assert!(said.message.contains("Reload this tab"), "{}", said.message);
        assert!(!said.message.contains("Nothing was changed"));
        assert!(!said.retry);
        let session = session_sentence(&state, Web).unwrap();
        assert!(session.contains("your saved data was closed in this tab"));
    }

    #[test]
    fn a_browser_without_space_says_what_to_do_and_a_desktop_does_not_name_one() {
        covers!("LOC-016");
        let full = |code| StoreState::Failed {
            error: Error::new(Category::Quota, code),
        };
        let advice =
            "The browser has no space left for this site. Free some space, then try again.";
        let of_disk = full(error_code!("store.disk_full"));
        let web = notice(&of_disk, Web).unwrap();
        assert!(web.message.ends_with(advice), "{}", web.message);
        assert!(
            web.message
                .contains("code store.disk_full. Nothing was changed.")
        );
        assert!(web.retry);
        for other in [
            notice(&of_disk, Desktop),
            notice(&full(error_code!("fake.full")), Web),
        ] {
            assert!(!other.unwrap().message.contains("browser"));
        }
    }

    #[test]
    fn what_the_engine_reads_from_the_saved_data_is_fixed_while_that_cannot_change() {
        covers!("ARC-045");
        let error = || Error::new(Category::Conflict, error_code!("fake.store"));
        let still = [
            StoreState::ReadOnly { reason: error() },
            StoreState::HeldElsewhere,
            StoreState::Failed { error: error() },
            StoreState::Absent,
        ];
        for state in &still {
            for setting in Setting::ALL {
                let fixed = why_fixed(setting, state).is_some();
                assert_eq!(fixed, setting.acts_once_saved(), "{setting:?} {state:?}");
            }
            assert!(why_not_reset(Section::Safety.settings(), state).is_some());
            // The switcher's grouping is the interface's own, among the engine's of Behavior.
            assert!(why_not_reset(Section::Behavior.settings(), state).is_none());
            assert!(why_not_reset(Section::Appearance.settings(), state).is_none());
        }
        for state in [StoreState::Opening, StoreState::Ready { created: false }] {
            for setting in Setting::ALL {
                assert!(why_fixed(setting, &state).is_none(), "{setting:?}");
            }
        }
    }
}
