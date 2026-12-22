//! A small Cloud Firestore in memory, for the tests of what reads one through a fake of the
//! `HttpClient` port: it answers the reads of the client (the listings, the document by its
//! name, and a query of a collection in the order of the names) from documents a test put there,
//! and refuses as a real project does when it is told to. The emulator's own behaviour is the
//! contract tests' matter, not this one's. Everything in it is made up.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

/// How the next requests are answered.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mood {
    #[default]
    Answers,
    /// 403 for want of a permission, which the answer names (KC-275).
    Refuses,
    /// 403 for an API that is not enabled (KC-182).
    Disabled,
    /// 404, as for a database that does not exist.
    NoDatabase,
    /// 400 for a request the service cannot serve, whose message is shown (FS-051).
    Invalid,
}

/// See the module documentation.
#[derive(Clone, Debug, Default)]
pub struct Documents {
    /// The fields of each document, by its database and its path.
    held: BTreeMap<(String, String), Value>,
    /// The databases as the listing gives them.
    databases: Vec<Value>,
    pub mood: Mood,
    /// How the listing of the databases is answered.
    pub listing: Mood,
}

/// The time every document was created and changed, and every read was made.
const CREATED: &str = "2026-12-01T08:30:00Z";
const CHANGED: &str = "2026-12-20T09:15:42.120934Z";
const READ: &str = "2026-12-19T00:00:00Z";

fn refusal(mood: Mood, permission: &str) -> Option<(u16, String)> {
    let (status, name, details) = match mood {
        Mood::Answers => return None,
        Mood::Refuses => (
            403,
            "PERMISSION_DENIED",
            json!([{"@type": "type.googleapis.com/google.rpc.ErrorInfo",
                "reason": "IAM_PERMISSION_DENIED", "domain": "googleapis.com",
                "metadata": {"permission": permission}}]),
        ),
        Mood::Disabled => (
            403,
            "PERMISSION_DENIED",
            json!([{"@type": "type.googleapis.com/google.rpc.ErrorInfo",
                "reason": "SERVICE_DISABLED", "domain": "googleapis.com",
                "metadata": {"service": "firestore.googleapis.com"}}]),
        ),
        Mood::NoDatabase => (404, "NOT_FOUND", json!([])),
        Mood::Invalid => (400, "INVALID_ARGUMENT", json!([])),
    };
    let error = json!({"error": {"code": status, "status": name,
        "message": "The request was refused.", "details": details}});
    Some((status, error.to_string()))
}

impl Documents {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Lists `database`, with the attributes of KC-040 in `attributes`.
    pub fn list(&mut self, project: &str, database: &str, attributes: &Value) {
        let mut listed = json!({
            "name": format!("projects/{project}/databases/{database}"),
            "locationId": "nam5",
            "type": "FIRESTORE_NATIVE",
            "databaseEdition": "STANDARD",
            "firestoreDataAccessMode": "DATA_ACCESS_MODE_ENABLED",
            "pointInTimeRecoveryEnablement": "POINT_IN_TIME_RECOVERY_DISABLED",
        });
        if let (Some(listed), Some(attributes)) = (listed.as_object_mut(), attributes.as_object()) {
            listed.extend(attributes.clone());
        }
        self.databases.push(listed);
    }

    /// Puts the document `path` with `fields`, as the REST API writes them.
    pub fn put(&mut self, database: &str, path: &str, fields: Value) {
        self.held
            .insert((database.to_owned(), path.to_owned()), fields);
    }

    pub fn remove(&mut self, database: &str, path: &str) {
        self.held.remove(&(database.to_owned(), path.to_owned()));
    }

    /// The answer to a request: its status and its body.
    #[must_use]
    pub fn answer(&self, path: &str, query: Option<&str>, body: &[u8]) -> (u16, String) {
        let path = path.replace("%28", "(").replace("%29", ")");
        if path.ends_with("/databases") {
            return refusal(self.listing, "datastore.databases.list")
                .unwrap_or_else(|| (200, json!({"databases": self.databases}).to_string()));
        }
        let Some((name, rest)) = path.split_once("/documents") else {
            return (200, String::from("{}"));
        };
        let name = name.trim_start_matches("/v1/");
        let database = name.rsplit('/').next().unwrap_or_default();
        let (parent, verb) = rest.rsplit_once(':').unwrap_or((rest, ""));
        let parent = parent.trim_start_matches('/');
        let permission = if verb == "batchGet" {
            "datastore.entities.get"
        } else {
            "datastore.entities.list"
        };
        if let Some(refused) = refusal(self.mood, permission) {
            return refused;
        }
        let body: Value = serde_json::from_slice(body).unwrap_or_default();
        let place = Place {
            held: self,
            name,
            database,
        };
        let answer = match verb {
            "listCollectionIds" => place.collections(parent, &body),
            "batchGet" => place.get(&body),
            "runQuery" => place.query(parent, &body),
            _ => place.list(parent, query.unwrap_or_default()),
        };
        (200, answer.to_string())
    }
}

/// A database that answers.
struct Place<'a> {
    held: &'a Documents,
    /// `projects/{project}/databases/{database}`.
    name: &'a str,
    database: &'a str,
}

fn count(of: Option<&Value>) -> usize {
    of.and_then(Value::as_u64)
        .and_then(|count| usize::try_from(count).ok())
        .unwrap_or(usize::MAX)
}

/// The entries from `start`, at most `size` of them, and the token of the next page.
fn page<T>(all: Vec<T>, start: usize, size: usize) -> (Vec<T>, Option<String>) {
    let next = start.saturating_add(size);
    let more = (next < all.len()).then(|| next.to_string());
    (all.into_iter().skip(start).take(size).collect(), more)
}

impl Place<'_> {
    /// The documents of this database, by their paths.
    fn documents(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.held
            .held
            .iter()
            .filter(|((database, _), _)| database == self.database)
            .map(|((_, path), fields)| (path.as_str(), fields))
    }

    fn written(&self, path: &str, fields: &Value) -> Value {
        json!({"name": format!("{}/documents/{path}", self.name), "fields": fields,
            "createTime": CREATED, "updateTime": CHANGED})
    }

    /// The IDs directly below `parent`, each once, and whether each is a document itself.
    fn below(&self, parent: &str) -> BTreeMap<String, bool> {
        let start = if parent.is_empty() {
            String::new()
        } else {
            format!("{parent}/")
        };
        let mut found = BTreeMap::new();
        for (path, _) in self.documents() {
            if let Some(rest) = path.strip_prefix(&start) {
                let (id, further) = rest.split_once('/').unwrap_or((rest, ""));
                *found.entry(id.to_owned()).or_insert(false) |= further.is_empty();
            }
        }
        found
    }

    fn collections(&self, parent: &str, body: &Value) -> Value {
        let ids: BTreeSet<String> = self.below(parent).into_keys().collect();
        let start = body.get("pageToken").and_then(Value::as_str);
        let start = start.and_then(|token| token.parse().ok()).unwrap_or(0);
        let (ids, next) = page(
            ids.into_iter().collect(),
            start,
            count(body.get("pageSize")),
        );
        let mut answer = json!({"collectionIds": ids});
        if let (Some(next), Some(answer)) = (next, answer.as_object_mut()) {
            answer.insert("nextPageToken".to_owned(), next.into());
        }
        answer
    }

    fn list(&self, collection: &str, query: &str) -> Value {
        let asked = |name: &str| {
            query
                .split('&')
                .find_map(|pair| pair.strip_prefix(name)?.strip_prefix('='))
        };
        let missing = asked("showMissing") == Some("true");
        let fields: BTreeMap<&str, &Value> = self.documents().collect();
        let documents: Vec<Value> = self
            .below(collection)
            .into_iter()
            .filter(|(_, held)| *held || missing)
            .map(|(id, _)| {
                let path = format!("{collection}/{id}");
                fields.get(path.as_str()).map_or_else(
                    || json!({"name": format!("{}/documents/{path}", self.name)}),
                    |fields| self.written(&path, fields),
                )
            })
            .collect();
        let number = |name: &str| asked(name).and_then(|text| text.parse::<usize>().ok());
        let (documents, next) = page(
            documents,
            number("pageToken").unwrap_or(0),
            number("pageSize").unwrap_or(usize::MAX),
        );
        let mut answer = json!({"documents": documents});
        if let (Some(next), Some(answer)) = (next, answer.as_object_mut()) {
            answer.insert("nextPageToken".to_owned(), next.into());
        }
        answer
    }

    fn get(&self, body: &Value) -> Value {
        let fields: BTreeMap<&str, &Value> = self.documents().collect();
        let start = format!("{}/documents/", self.name);
        let asked = body.get("documents").and_then(Value::as_array);
        asked
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|name| {
                let path = name.strip_prefix(&start).unwrap_or(name);
                match fields.get(path) {
                    Some(fields) => {
                        json!({"found": self.written(path, fields), "readTime": READ})
                    }
                    None => json!({"missing": name, "readTime": READ}),
                }
            })
            .collect()
    }

    fn query(&self, parent: &str, body: &Value) -> Value {
        let query = body.get("structuredQuery").cloned().unwrap_or_default();
        let id = query
            .pointer("/from/0/collectionId")
            .and_then(Value::as_str);
        let collection = [parent, id.unwrap_or_default()].join("/");
        let start = format!("{}/", collection.trim_start_matches('/'));
        let after = query
            .pointer("/startAt/values/0/referenceValue")
            .and_then(Value::as_str)
            .and_then(|name| name.rsplit("/documents/").next());
        let found: Vec<Value> = self
            .documents()
            .filter(|(path, _)| {
                path.strip_prefix(&start)
                    .is_some_and(|rest| !rest.contains('/'))
                    && after.is_none_or(|after| *path > after)
            })
            .take(count(query.get("limit")))
            .map(|(path, fields)| json!({"document": self.written(path, fields), "readTime": READ}))
            .collect();
        if found.is_empty() {
            json!([{"readTime": READ}])
        } else {
            found.into()
        }
    }
}
