//! What to do about a refusal (CON-103, CON-023): the smallest predefined role that grants a
//! missing permission, the service to enable, and the copyable `gcloud` command for each.
//!
//! The role table holds only the permissions the M1 probes and the project listing can lack, each
//! with the register entry that names its role. A permission outside the table gives no role:
//! FireCraft never guesses one.
//!
//! The command is text for the user to paste; FireCraft never runs it. It is built from constants
//! and from values each checked against the characters its kind allows ([`ProjectId`], [`Role`],
//! [`ServiceName`], [`Principal`]), every one of which stands for itself in the shells a user
//! pastes into, so that nothing an answer or a user supplied can add to the command.

use std::fmt;

use firecraft_model::{Category, Error, error_code};
use firecraft_ports::Url;

use crate::received::ReceivedText;
use crate::refusal::{Refusal, RefusalKind};
use crate::request::ProjectId;

pub mod commands;

/// Service Usage Consumer, which holds `serviceusage.services.use`, the permission a caller needs
/// on the project named in `x-goog-user-project` (KC-272, CON-023).
pub const SERVICE_USAGE_CONSUMER: Role = Role("roles/serviceusage.serviceUsageConsumer");

/// The permission each role below grants, the role, and the register entry that says so.
pub const ROLE_TABLE: &[(&str, Role, &str)] = &[
    // The Firestore probe (KC-011).
    (
        "datastore.databases.list",
        Role("roles/datastore.viewer"),
        "KC-173",
    ),
    // The Authentication probe: `accounts:batchGet` requires it (KC-050).
    (
        "firebaseauth.users.get",
        Role("roles/firebaseauth.viewer"),
        "KC-173",
    ),
    // The Realtime Database probe (KC-012).
    (
        "firebasedatabase.instances.list",
        Role("roles/firebasedatabase.viewer"),
        "KC-173",
    ),
    // The Cloud Storage probe (KC-013). A Beta role.
    (
        "firebasestorage.buckets.list",
        Role("roles/firebasestorage.viewer"),
        "KC-173",
    ),
    // Cloud Storage's own bucket listing, which its `forbidden` answer may name (KC-276). A Beta
    // role, grantable on a bucket.
    (
        "storage.buckets.list",
        Role("roles/storage.bucketViewer"),
        "KC-173",
    ),
    // `projects.get` (KC-293). Firebase Viewer is the only role the register names for it.
    (
        "firebase.projects.get",
        Role("roles/firebase.viewer"),
        "KC-173",
    ),
    // The quota project of `x-goog-user-project`.
    (
        "serviceusage.services.use",
        SERVICE_USAGE_CONSUMER,
        "KC-272",
    ),
];

/// A predefined role, such as `roles/datastore.viewer`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Role(&'static str);

impl Role {
    /// The role's name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        self.0
    }

    /// Whether the name is `roles/` followed by letters, digits and dots: the characters a
    /// predefined role's name has, each standing for itself on a command line.
    #[must_use]
    pub fn is_valid(self) -> bool {
        self.0.strip_prefix("roles/").is_some_and(|rest| {
            !rest.is_empty() && rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '.')
        })
    }
}

/// The smallest predefined role that grants `permission`, from [`ROLE_TABLE`]; `None` for a
/// permission the table does not hold.
#[must_use]
pub fn role_for(permission: &str) -> Option<Role> {
    ROLE_TABLE
        .iter()
        .find(|(known, _, _)| *known == permission)
        .map(|(_, role, _)| *role)
}

/// A service name such as `firestore.googleapis.com`, checked for a command line: lower-case
/// letters, digits, `-` and `.`, with at least one dot, at most 100 characters.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct ServiceName(String);

impl ServiceName {
    /// Checks `text`.
    ///
    /// # Errors
    ///
    /// `InvalidInput` with code `clients.service_invalid`; the text is not in the error.
    pub fn parse(text: &str) -> Result<Self, Error> {
        let allowed = text
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '.'));
        let shaped = text.contains('.') && !text.starts_with(['.', '-']) && text.len() <= 100;
        if allowed && shaped {
            Ok(Self(text.to_owned()))
        } else {
            Err(Error::new(
                Category::InvalidInput,
                error_code!("clients.service_invalid"),
            ))
        }
    }

    /// The name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for ServiceName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ServiceName(<redacted>)")
    }
}

/// The principal a role is granted to: the e-mail address of a user or a service account, checked
/// for a command line.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Principal(String);

impl Principal {
    /// Checks `address`: before the `@`, letters, digits and `.`, `_`, `+`, `-`; after it, letters,
    /// digits, `.` and `-` with at least one dot; at most 254 characters. Characters a shell reads
    /// (quotes, `$`, `%`, `;`, spaces) are refused.
    ///
    /// # Errors
    ///
    /// `InvalidInput` with code `clients.principal_invalid`; the address is not in the error.
    pub fn parse(address: &str) -> Result<Self, Error> {
        let valid = address.len() <= 254
            && address.split_once('@').is_some_and(|(local, domain)| {
                !local.is_empty()
                    && local
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'))
                    && domain.contains('.')
                    && !domain.starts_with(['.', '-'])
                    && domain
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
            });
        if valid {
            Ok(Self(address.to_owned()))
        } else {
            Err(Error::new(
                Category::InvalidInput,
                error_code!("clients.principal_invalid"),
            ))
        }
    }

    /// The address.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether the address is a service account's: one ending in `.gserviceaccount.com`
    /// (CON-023).
    #[must_use]
    pub fn is_service_account(&self) -> bool {
        self.0.ends_with(".gserviceaccount.com")
    }
}

/// An identifier: not shown (SEC-041).
impl fmt::Debug for Principal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Principal(<redacted>)")
    }
}

/// What the user can do about a refusal.
#[derive(Clone, PartialEq, Eq)]
pub enum Remedy {
    /// Grant `role`, the smallest predefined role holding the missing permission (KC-173).
    GrantRole {
        /// The role.
        role: Role,
    },
    /// The answer named a permission the table does not hold: name the permission, and no role.
    NoKnownRole,
    /// The answer named no permission: name the request (CON-103).
    NameTheRequest,
    /// Enable the API: the service the answer named, and its enable link (KC-182, KC-279).
    EnableService {
        /// The service, as the answer named it.
        service: Option<ReceivedText>,
        /// The link of the answer that enables it, for the opener's rules to judge.
        link: Option<Url>,
    },
    /// The quota project refused the caller: grant Service Usage Consumer on it (CON-023, KC-272).
    /// For a Google sign-in connection the engine first offers to send no header.
    GrantServiceUsageConsumer,
    /// The token lacks the scope: grant the scope; a role would not help (KC-277).
    GrantScope,
    /// Nothing the user can grant: the credential, a missing resource, a quota, or Google's side.
    Nothing,
}

impl fmt::Debug for Remedy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::GrantRole { role } => f.debug_struct("GrantRole").field("role", role).finish(),
            Self::NoKnownRole => f.write_str("NoKnownRole"),
            Self::NameTheRequest => f.write_str("NameTheRequest"),
            Self::EnableService { service, link } => f
                .debug_struct("EnableService")
                .field("service", &service.is_some())
                .field("link", &link.is_some())
                .finish(),
            Self::GrantServiceUsageConsumer => f.write_str("GrantServiceUsageConsumer"),
            Self::GrantScope => f.write_str("GrantScope"),
            Self::Nothing => f.write_str("Nothing"),
        }
    }
}

/// What the user can do about `refusal`.
#[must_use]
pub fn remedy(refusal: &Refusal) -> Remedy {
    match refusal.kind() {
        RefusalKind::PermissionMissing => refusal
            .permission()
            .and_then(|permission| role_for(permission.as_received()))
            .map_or(Remedy::NoKnownRole, |role| Remedy::GrantRole { role }),
        RefusalKind::RefusedUnnamed => Remedy::NameTheRequest,
        RefusalKind::ServiceDisabled => Remedy::EnableService {
            service: refusal.service().cloned(),
            link: refusal.enable_link().cloned(),
        },
        RefusalKind::UserProjectDenied => Remedy::GrantServiceUsageConsumer,
        RefusalKind::ScopeInsufficient => Remedy::GrantScope,
        RefusalKind::Unauthenticated
        | RefusalKind::NotFound
        | RefusalKind::RateLimited
        | RefusalKind::InvalidArgument
        | RefusalKind::PreconditionFailed
        | RefusalKind::AlreadyExists
        | RefusalKind::PreconditionNotMet
        | RefusalKind::Aborted
        | RefusalKind::ServerFailed
        | RefusalKind::Unexpected => Remedy::Nothing,
    }
}

/// The `gcloud` command that would carry out `remedy` on `project` for `principal`, for the user
/// to copy; `None` when the remedy is not a grant or an enablement, or when a value does not pass
/// its check. For [`Remedy::GrantServiceUsageConsumer`], `project` is the quota project.
#[must_use]
pub fn command(remedy: &Remedy, project: &ProjectId, principal: &Principal) -> Option<String> {
    match remedy {
        Remedy::GrantRole { role } => grant(project, principal, *role),
        Remedy::GrantServiceUsageConsumer => grant(project, principal, SERVICE_USAGE_CONSUMER),
        Remedy::EnableService {
            service: Some(service),
            ..
        } => {
            let service = ServiceName::parse(service.as_received()).ok()?;
            Some(commands::enable_service_command(project, &service))
        }
        Remedy::EnableService { service: None, .. }
        | Remedy::NoKnownRole
        | Remedy::NameTheRequest
        | Remedy::GrantScope
        | Remedy::Nothing => None,
    }
}

fn grant(project: &ProjectId, principal: &Principal, role: Role) -> Option<String> {
    role.is_valid()
        .then(|| commands::grant_role_command(project, principal, role))
}

#[cfg(test)]
mod tests;
