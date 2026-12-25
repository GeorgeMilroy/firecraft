//! What becomes of the service account key that a connection uses, once it is given another or is
//! removed, in words (SEC-007, SEC-076, CON-054, CON-101).
//!
//! Several connections can use one key, and it is deleted with the last of them alone. Whoever
//! replaces a key that leaked must not read that it is gone while it is still saved.

use firecraft_engine::commands::connections::OldKey;
use firecraft_i18n::tr;
use firecraft_ports::PlatformKind;

use super::home::key_stays;

/// What replacing `key` does to it, for the user to read before; `None` when it is not saved here.
#[must_use]
pub fn when_replaced(key: &OldKey, platform: PlatformKind) -> Option<String> {
    let new = (key.on_device && platform == PlatformKind::Web).then(|| {
        tr!(
            "The new one is kept for this session only, until you save it on the connection's \
             overview."
        )
    });
    joined(becomes_of(key, platform), new)
}

/// What replacing `key` does to that one alone; `None` when it is not saved here.
#[must_use]
pub fn becomes_of(key: &OldKey, platform: PlatformKind) -> Option<String> {
    let goes = || match platform {
        PlatformKind::Web => {
            tr!("The key saved in this browser is deleted when it is replaced.")
        }
        PlatformKind::Desktop => {
            tr!("The key saved on this device is deleted when it is replaced.")
        }
    };
    stays(key, platform).or_else(|| is_deleted(key).then(goes))
}

/// What became of `key`, which was replaced; `None` when it was not saved here.
#[must_use]
pub fn once_replaced(key: &OldKey, platform: PlatformKind) -> Option<String> {
    let gone = || match platform {
        PlatformKind::Web => tr!("The old key was deleted from this browser."),
        PlatformKind::Desktop => tr!("The old key was deleted from this device."),
    };
    stays(key, platform).or_else(|| is_deleted(key).then(gone))
}

/// That `key` stays saved after the connection `name` was removed; `None` when it does not.
#[must_use]
pub fn once_removed(name: &str, key: &OldKey) -> Option<String> {
    let others = key.stays_for();
    let may = || {
        let may = key_stays(0, key.perhaps_copies)?;
        Some(format!("{} {may}", tr!("{name} was removed.", name = name)))
    };
    let stays = (others > 0).then(|| {
        tr!(
            one: "{name} was removed. Its service account key is still saved here, because {count} \
                  other connection uses it.",
            other: "{name} was removed. Its service account key is still saved here, because \
                    {count} other connections use it.",
            count = others,
            name = name,
        )
    });
    stays.or_else(may)
}

/// Nothing keeps the key.
const fn is_deleted(key: &OldKey) -> bool {
    key.on_device && key.destroyed
}

/// That the key stays, for whom, and what to do about it.
fn stays(key: &OldKey, platform: PlatformKind) -> Option<String> {
    let others = key.stays_for();
    let for_others = (others > 0).then(|| match platform {
        PlatformKind::Web => tr!(
            one: "The old key stays saved in this browser, because {count} other connection uses \
                  it. To delete it here, replace it there too, or remove that connection.",
            other: "The old key stays saved in this browser, because {count} other connections use \
                    it. To delete it here, replace it there too, or remove those connections.",
            count = others,
        ),
        PlatformKind::Desktop => tr!(
            one: "The old key stays saved on this device, because {count} other connection uses \
                  it. To delete it here, replace it there too, or remove that connection.",
            other: "The old key stays saved on this device, because {count} other connections use \
                    it. To delete it here, replace it there too, or remove those connections.",
            count = others,
        ),
    });
    let for_unreadable = key.kept_for_unreadable.then(|| {
        tr!(
            "The old key is kept, because a saved connection that cannot be read may still use it. \
             Settings → Data lists what cannot be read."
        )
    });
    // Of a key that stays anyway, nothing is left to find out.
    let perhaps = key.perhaps_copies;
    let may = (for_others.is_none() && perhaps > 0).then(|| {
        tr!(
            one: "The old key may stay saved here: {count} other connection has a key of the same \
                  service account, and it cannot be told whether it is the same one.",
            other: "The old key may stay saved here: {count} other connections have a key of the \
                    same service account, and it cannot be told whether it is the same one.",
            count = perhaps,
        )
    });
    joined(for_others.or(may), for_unreadable)
}

pub(super) fn joined(first: Option<String>, second: Option<String>) -> Option<String> {
    match (first, second) {
        (Some(first), Some(second)) => Some(format!("{first} {second}")),
        (first, second) => first.or(second),
    }
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    reason = "a test reports a failed unwrap as its failure"
)]
mod tests {
    use firecraft_testkit::covers;

    use super::*;

    const KEY: OldKey = OldKey {
        on_device: true,
        destroyed: true,
        other_connections: 0,
        other_copies: 0,
        perhaps_copies: 0,
        kept_for_unreadable: false,
    };

    #[test]
    fn a_key_is_said_to_be_deleted_only_when_nothing_keeps_it() {
        covers!("SEC-076", "SEC-007");
        let shared = OldKey {
            destroyed: false,
            other_connections: 1,
            ..KEY
        };
        let copied = OldKey {
            other_copies: 2,
            ..KEY
        };
        let perhaps = OldKey {
            perhaps_copies: 1,
            ..KEY
        };
        let unreadable = OldKey {
            destroyed: false,
            kept_for_unreadable: true,
            ..KEY
        };
        for platform in [PlatformKind::Web, PlatformKind::Desktop] {
            let said = |key: &OldKey| {
                let before = when_replaced(key, platform).unwrap();
                (before, once_replaced(key, platform).unwrap())
            };
            let (before, after) = said(&KEY);
            assert!(before.contains("is deleted"), "{before}");
            assert!(after.contains("was deleted"), "{after}");
            assert_eq!(once_removed("One", &KEY), None);
            for (key, count) in [(&shared, "1 other connection"), (&copied, "2 other")] {
                let (before, after) = said(key);
                for said in [&before, &after] {
                    assert!(said.contains("stays saved"), "{said}");
                    assert!(said.contains(count), "{said}");
                    assert!(!said.contains("deleted"), "{said}");
                }
                assert!(once_removed("One", key).unwrap().contains(count));
            }
            // It cannot be told whether another connection has it.
            let (before, after) = said(&perhaps);
            for said in [before, after, once_removed("One", &perhaps).unwrap()] {
                assert!(said.contains("may ") && !said.contains("deleted"), "{said}");
            }
            let (before, after) = said(&unreadable);
            assert!(before.contains("cannot be read"), "{before}");
            assert!(after.contains("cannot be read"), "{after}");
        }
    }

    #[test]
    fn nothing_is_said_of_a_key_that_is_not_saved_here() {
        covers!("SEC-076");
        let held = OldKey {
            on_device: false,
            other_connections: 1,
            ..KEY
        };
        assert_eq!(when_replaced(&held, PlatformKind::Web), None);
        assert_eq!(once_replaced(&held, PlatformKind::Web), None);
        assert_eq!(once_removed("One", &held), None);
    }
}
