//! Which kind of request a path is, for the tests that hold the privacy statement (SEC-093) to
//! what the code can send and to what a session sends. The names are those of the statement's
//! kinds (`firecraft_ui_core::app::privacy::RequestKind`), which this crate does not depend on.

/// The kind of the request to `path`, or `None` for a path the statement knows nothing of.
#[must_use]
pub fn kind_of(path: &str) -> Option<&'static str> {
    let kind = match path {
        "/token" => "Token",
        "/revoke" => "Revocation",
        "/tokeninfo" => "TokenInformation",
        "/v1beta1/projects" => "Projects",
        "/" | "/emulators" | "/api/config" | "/v0" | "/b" => "EmulatorProbe",
        _ => return kind_of_project(path),
    };
    Some(kind)
}

fn kind_of_project(path: &str) -> Option<&'static str> {
    let (version, rest) = path.split_once("/projects/")?;
    let (_, rest) = rest.split_once('/').unwrap_or((rest, ""));
    let in_database = rest
        .strip_prefix("databases/")
        .and_then(|rest| rest.split_once('/'))
        .map(|(_, documents)| documents);
    Some(match (version, rest, in_database) {
        ("/v1beta1", "", _) => "Project",
        ("/v1", "databases", _) => "Databases",
        ("/v1", "accounts:batchGet", _) => "Accounts",
        ("/v1beta", "locations/-/instances", _) => "Instances",
        ("/v1beta", "buckets", _) => "Buckets",
        ("/v1", _, Some(documents)) => match documents.rsplit_once(':') {
            Some((_, "listCollectionIds")) => "CollectionIds",
            Some((_, "batchGet")) => "DocumentsByName",
            Some((_, "runQuery")) => "Query",
            Some((_, "runAggregationQuery")) => "Aggregation",
            Some((_, "commit")) => "Changes",
            None if documents.starts_with("documents/") => "Documents",
            _ => return None,
        },
        _ => return None,
    })
}
