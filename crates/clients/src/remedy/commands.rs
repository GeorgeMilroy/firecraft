//! The text of the two `gcloud` commands CON-103 offers to copy, as the reference of the Google
//! Cloud CLI gives them (KC-399): `gcloud projects add-iam-policy-binding PROJECT_ID
//! --member=KIND:ADDRESS --role=ROLE`, with `user:` for a user and `serviceAccount:` for a
//! service account, and `gcloud services enable SERVICE --project=PROJECT_ID`.
//!
//! The grant names `--condition=None`, which the reference gives as the way to add "a binding
//! without a condition": the binding FireCraft describes has none, and the command then says so
//! itself whatever conditions the project's policy already holds.
//!
//! FireCraft never runs either command: the text is shown for the user to copy.

use crate::request::ProjectId;

use super::{Principal, Role, ServiceName};

/// The command that grants `role` on `project` to `principal`.
#[must_use]
pub fn grant_role_command(project: &ProjectId, principal: &Principal, role: Role) -> String {
    let kind = if principal.is_service_account() {
        "serviceAccount"
    } else {
        "user"
    };
    format!(
        "gcloud projects add-iam-policy-binding {} --member={kind}:{} --role={} --condition=None",
        project.as_str(),
        principal.as_str(),
        role.as_str()
    )
}

/// The command that enables `service` on `project`.
#[must_use]
pub fn enable_service_command(project: &ProjectId, service: &ServiceName) -> String {
    format!(
        "gcloud services enable {} --project={}",
        service.as_str(),
        project.as_str()
    )
}

#[cfg(test)]
mod tests {
    use super::{enable_service_command, grant_role_command};
    use crate::remedy::{Principal, Role, ServiceName};
    use crate::request::ProjectId;
    use firecraft_testkit::covers;

    /// The syntax of both commands, as KC-399 records it.
    #[test]
    fn the_grant_and_enable_commands_are_written_as_the_reference_gives_them() {
        covers!("CON-103");
        let project = ProjectId::parse("demo-project").unwrap();
        assert_eq!(
            grant_role_command(
                &project,
                &Principal::parse("someone@example.com").unwrap(),
                Role("roles/datastore.viewer")
            ),
            "gcloud projects add-iam-policy-binding demo-project \
             --member=user:someone@example.com --role=roles/datastore.viewer --condition=None"
        );
        assert_eq!(
            grant_role_command(
                &project,
                &Principal::parse("deploy@demo-project.iam.gserviceaccount.com").unwrap(),
                Role("roles/firebaseauth.viewer")
            ),
            "gcloud projects add-iam-policy-binding demo-project \
             --member=serviceAccount:deploy@demo-project.iam.gserviceaccount.com \
             --role=roles/firebaseauth.viewer --condition=None"
        );
        assert_eq!(
            enable_service_command(
                &project,
                &ServiceName::parse("firestore.googleapis.com").unwrap()
            ),
            "gcloud services enable firestore.googleapis.com --project=demo-project"
        );
    }
}
