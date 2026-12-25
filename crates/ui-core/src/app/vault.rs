//! What the interface says of the passphrase that protects the web app's saved data (SEC-078,
//! SEC-129, SEC-130).

use firecraft_engine::commands::vault::VaultStatus;
use firecraft_i18n::tr;
use firecraft_model::Error;
use firecraft_ports::vault::{self, VaultState};

use super::front::vault::Deed;
use super::view::{self, ErrorReport};

/// The fewest characters of a passphrase.
pub const LEAST: usize = vault::MIN_SCALAR_VALUES;

/// The vault's state, as the shell always shows it: a word or two, and the whole name, which
/// begins with them (SEC-129).
#[must_use]
pub fn state_words(state: VaultState) -> (String, String) {
    match state {
        VaultState::NoPassphrase => (
            tr!("No passphrase"),
            tr!("No passphrase protects the data saved in this browser"),
        ),
        VaultState::Locked => (
            tr!("Locked"),
            tr!("Locked: the data saved in this browser is not open"),
        ),
        VaultState::Unlocked => (
            tr!("Unlocked"),
            tr!("Unlocked with your passphrase: the data saved in this browser"),
        ),
    }
}

/// What a deed that ended says.
#[must_use]
pub fn done(deed: Deed) -> String {
    match deed {
        Deed::Set => tr!(
            "The passphrase is set. This browser now asks for it each time FireCraft opens your \
             saved data."
        ),
        Deed::Change => tr!("The passphrase was changed. Other tabs ask for the new one."),
        Deed::Remove => tr!(
            "The passphrase was removed, with every credential saved in this browser. Your \
             connections ask for theirs again."
        ),
    }
}

/// The deed was done, but what it left could not be read.
pub(super) fn warned(status: &VaultStatus) -> Option<String> {
    let code = status.warning?;
    Some(tr!(
        "The passphrase was accepted, but which credentials are saved could not be read (code \
         {code}).",
        code = code
    ))
}

#[must_use]
pub fn did_not_go_on() -> String {
    tr!("FireCraft could not go on without the saved data.")
}

/// Why the engine refused a passphrase, or what was done with it.
#[must_use]
pub fn why_not(error: &Error) -> ErrorReport {
    let code = error.code();
    let said = if code == vault::WRONG {
        tr!("That is not the passphrase. Nothing was changed; try it again.")
    } else if code == vault::TOO_SHORT {
        too_short()
    } else if code == vault::DERIVATION_FAILED {
        tr!(
            "This browser could not work out the key, often for want of memory. Nothing was \
             changed. Close other tabs, then try again."
        )
    } else if code == vault::COST_TOO_LOW
        || code == vault::COST_TOO_HIGH
        || code == vault::RECORD_UNREADABLE
    {
        tr!(
            "What this browser keeps about the passphrase is damaged or was altered, so FireCraft \
             does not use it. Your saved data cannot be opened with it."
        )
    } else if code == vault::STORE_TOO_LARGE {
        tr!(
            "There is more saved data than can be sealed again at once. Clear what you do not \
             need below, then set the passphrase."
        )
    } else if code == vault::STORE_NOT_CLEAN {
        tr!(
            "Part of the saved data cannot be read, so it cannot be sealed again. Clear the kinds \
             that say so below, then set the passphrase."
        )
    } else if code == vault::PREMIGRATION_COPY {
        tr!(
            "The copy kept before an update has to go first. Delete it below, or wait until the \
             update has finished."
        )
    } else if code == vault::NOT_SET {
        tr!("There is no passphrase any more: another tab removed it.")
    } else if code == vault::ALREADY_SET {
        tr!("Another tab has set a passphrase meanwhile. Load this page again to unlock with it.")
    } else if code == vault::NOT_AT_ROOT {
        not_at_root()
    } else if code == firecraft_engine::CONFIRMATION_REQUIRED {
        tr!(
            "The credentials saved here changed while you were asked, so the passphrase was kept. \
             Look at the list again."
        )
    } else {
        return view::report(error, &tr!("The passphrase could not be used."));
    };
    // The sentence says what to do, so the general next step of the error is left out.
    ErrorReport {
        category: String::new(),
        next_step: String::new(),
        ..view::stated(error, said)
    }
}

/// A passphrase that is too short, whoever finds it.
#[must_use]
pub fn too_short() -> String {
    tr!("Use at least {least} characters.", least = LEAST)
}

#[must_use]
pub fn not_at_root() -> String {
    tr!(
        "A passphrase can be set only where FireCraft runs at the root of its site, not in a \
         folder of it."
    )
}

/// What the unlock screen says first.
#[must_use]
pub fn locked() -> String {
    tr!(
        "What FireCraft saved in this browser is protected by your passphrase. Until you give it, \
         nothing of it is read and your settings are the defaults."
    )
}

/// The tab goes on without the locked saved data (SEC-125, SEC-129).
#[must_use]
pub fn going_without() -> String {
    tr!(
        "You went on without the saved data, so FireCraft saves nothing: what you change lasts \
         until the tab closes. Load this page again to unlock what is saved. The desktop app for \
         Windows and macOS keeps your projects and settings on your computer."
    )
}

/// Nobody can bring a passphrase back, and what is left to do.
#[must_use]
pub fn forgotten() -> String {
    tr!(
        "Nobody can recover a passphrase, not even FireCraft. You can go on without the saved data \
         until this tab closes, or erase all of it and start again. Erasing does not touch your \
         Firebase projects."
    )
}

/// What a passphrase does, before one is set.
#[must_use]
pub fn unprotected() -> String {
    tr!(
        "Without a passphrase, credentials last until the tab closes, and whoever can use this \
         browser profile can open the rest of what is saved here. With one, what is saved opens \
         only with it, and each tab asks for it."
    )
}

#[must_use]
pub fn protected() -> String {
    tr!("A passphrase protects what is saved in this browser. Each tab asks for it.")
}

/// Said where one is chosen (SEC-130).
#[must_use]
pub fn no_recovery() -> String {
    tr!(
        "Write it down somewhere safe. If you forget it, your saved data is lost: nobody can \
         recover it."
    )
}

/// How many credentials removing the passphrase deletes that no connection here names.
#[must_use]
pub fn unnamed(count: u64) -> Option<String> {
    (count > 0).then(|| {
        tr!(
            one: "{count} more credential that no connection here names is deleted too.",
            other: "{count} more credentials that no connection here names are deleted too.",
            count = count,
        )
    })
}
