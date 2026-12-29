//! A small Cloud Firestore in memory, for the tests of what reads one through a fake of the
//! `HttpClient` port: it answers the reads of the client (the listings, the document by its
//! name, a query and its counts) from documents a test put there, compared as the local filter
//! compares them (FS-053), and refuses as a real project does when it is told to. The emulator's
//! own behaviour is the contract tests' matter, not this one's. Everything in it is made up.
//!
//! It applies commits too ([`Documents::commit`]), as the emulator was seen to: a commit is applied
//! whole or not at all (KC-031), a refused precondition answers as KC-541 records, a mask sets the
//! fields it names, removes those the body lacks and keeps the rest (KC-477, KC-571), a path quoted
//! in backticks names one field (KC-572), and a write that changes nothing keeps the document's
//! update time (KC-612). A stored −0.0 is answered as 0.0 (KC-610).
//!
//! A query and its counts are read at the time the request names (KC-546, KC-568): as the documents
//! were before the commits and the changes that came after it.
//!
//! A commit that is not well formed, or that holds what the limits of the model refuse, changes
//! nothing and answers 400 INVALID_ARGUMENT. So does one that FireCraft never means to send,
//! whatever a server makes of it: no write at all, an empty mask, paths of a mask that overlap, and
//! fields that the mask does not name.

use std::collections::{BTreeMap, BTreeSet};

use std::cmp::Ordering;
use std::sync::Arc;

use firecraft_model::firestore::query::{
    Cursor, Direction, Order, Query, compare_values, document_name_field, field_value,
    filter_matches, read_pasted,
};
use firecraft_model::firestore::{
    DatabaseName, Document, DocumentPath, Edition, FieldPath, Timestamp, Value as Held, rest,
    validate_write,
};
use firecraft_model::json::{Limits, read};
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
    /// 429, as for a quota that is used up (FS-051).
    Busy,
    /// 404, as for a database that does not exist.
    NoDatabase,
    /// 400 for a request the service cannot serve, whose message is shown (FS-051).
    Invalid,
    /// 400 for a query that needs an index, with the console's address in the message (KC-475).
    Unindexed,
    /// The same with an address of more than 5,000 characters.
    UnindexedAtLength,
    /// 400, as the emulator refuses to read documents downwards by their ID alone (KC-544).
    NoKeyScans,
    /// 200, and the stream of a query ends in an error after this many documents (KC-468).
    Breaks(usize),
    /// 200 with something else than what was asked for.
    Garbles,
    /// 200 with one byte more than any answer may have (SEC-061).
    Overflows,
}

/// The documents as they were, and their times.
#[derive(Clone, Debug)]
struct Before {
    held: BTreeMap<(String, String), Value>,
    times: BTreeMap<(String, String), (Option<u32>, u32)>,
}

/// See the module documentation.
#[derive(Clone, Debug, Default)]
pub struct Documents {
    /// The time that queries are read at, where it is not that of the others.
    pub queried_at: Option<String>,
    /// Documents are answered without the time that they were changed at.
    pub undated: bool,
    /// The fields of each document, by its database and its path.
    held: BTreeMap<(String, String), Value>,
    /// The names that some documents are answered with in place of their own; none for no name.
    named: BTreeMap<(String, String), Option<String>>,
    /// The databases as the listing gives them.
    databases: Vec<Value>,
    pub mood: Mood,
    /// How the listing of the databases is answered.
    pub listing: Mood,
    /// When each document was created and last changed, where a commit or [`Documents::change`] did
    /// it: the number of the change ([`time_of`]).
    times: BTreeMap<(String, String), (Option<u32>, u32)>,
    /// How many changes there were.
    changes: u32,
    /// What there was before each of them, for the reads at an earlier time.
    before: Vec<Arc<Before>>,
}

const INVALID: (u16, &str) = (400, "INVALID_ARGUMENT");

/// The time every document a test put was created and changed, and every read was made; a query is
/// read at the time of the last change once there was one.
const CREATED: &str = "2026-12-01T08:30:00Z";
const CHANGED: &str = "2026-12-20T09:15:42.120934Z";
const READ: &str = "2026-12-19T00:00:00Z";

/// The time of the change of this number: after every other time here.
fn time_of(change: u32) -> String {
    let (minute, second) = (change / 60 % 60, change % 60);
    format!("2026-12-21T10:{minute:02}:{second:02}.000001Z")
}

/// The value at the field path `segments` of `fields`, as the REST API nests them.
fn rest_value<'a>(fields: &'a Value, segments: &[String]) -> Option<&'a Value> {
    let (first, rest) = segments.split_first()?;
    let value = fields.get(first)?;
    if rest.is_empty() {
        return Some(value);
    }
    rest_value(value.pointer("/mapValue/fields")?, rest)
}

/// Sets that value, making the maps above it, or removes it.
fn set_rest_value(fields: &mut Value, segments: &[String], value: Option<Value>) {
    let (Some((first, rest)), Some(members)) = (segments.split_first(), fields.as_object_mut())
    else {
        return;
    };
    if rest.is_empty() {
        match value {
            Some(value) => _ = members.insert(first.clone(), value),
            None => _ = members.remove(first),
        }
        return;
    }
    let is_map = members
        .get(first)
        .is_some_and(|held| held.get("mapValue").is_some());
    if !is_map {
        if value.is_none() {
            return;
        }
        members.insert(first.clone(), json!({"mapValue": {}}));
    }
    if let Some(map) = members
        .get_mut(first)
        .and_then(|held| held.get_mut("mapValue"))
        .and_then(Value::as_object_mut)
    {
        let inner = map.entry("fields").or_insert_with(|| json!({}));
        set_rest_value(inner, rest, value);
    }
}

/// Those of `fields` that are `asked` for, each inside the maps above it.
fn projected(fields: &Value, asked: &[FieldPath]) -> Value {
    let mut kept = json!({});
    for path in asked {
        if let Some(value) = rest_value(fields, path.segments()) {
            set_rest_value(&mut kept, path.segments(), Some(value.clone()));
        }
    }
    kept
}

/// Whether two of `paths` are the same or one is above the other.
fn overlap(paths: &[FieldPath]) -> bool {
    paths.iter().enumerate().any(|(index, path)| {
        let others = paths.iter().enumerate();
        others
            .into_iter()
            .any(|(other, above)| index != other && path.segments().starts_with(above.segments()))
    })
}

/// Whether `fields` holds a value at no path of `mask` and above none.
fn exceeds(fields: &Value, mask: &[FieldPath], above: &[String]) -> bool {
    fields
        .as_object()
        .into_iter()
        .flatten()
        .any(|(name, value)| {
            let place = [above, std::slice::from_ref(name)].concat();
            if mask.iter().any(|path| place.starts_with(path.segments())) {
                return false;
            }
            let leads = mask.iter().any(|path| path.segments().starts_with(&place));
            match value.pointer("/mapValue/fields") {
                Some(inner) if leads => exceeds(inner, mask, &place),
                _ => true,
            }
        })
}

/// `value` with every −0.0 in it as 0.0 (KC-610).
fn without_negative_zero(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(without_negative_zero),
        Value::Object(members) => {
            for (name, member) in members {
                if name == "doubleValue" && member.as_f64() == Some(0.0) {
                    *member = json!(0.0);
                } else {
                    without_negative_zero(member);
                }
            }
        }
        _ => {}
    }
}

/// Whether a server would store `fields` at `path` of the database `name`, as the model judges it.
fn stores(name: &str, path: &str, fields: &Value) -> bool {
    let database = name
        .strip_prefix("projects/")
        .and_then(|rest| rest.split_once("/databases/"))
        .and_then(|(project, database)| DatabaseName::new(project, database));
    let limits = Limits {
        max_bytes: usize::MAX,
        max_depth: usize::MAX,
    };
    let fields = read(fields.to_string().as_bytes(), limits)
        .ok()
        .and_then(|fields| rest::read_fields(&fields).ok());
    let (Some(database), Some(path), Some(fields)) =
        (database, DocumentPath::from_text(path), fields)
    else {
        return false;
    };
    validate_write(Edition::Standard, &database, &path, &fields)
        .listed()
        .is_empty()
}

fn refusal(mood: Mood, permission: &str) -> Option<(u16, String)> {
    if mood == Mood::Garbles {
        return Some((200, String::from("\"something else\"")));
    }
    if mood == Mood::Overflows {
        return Some((200, " ".repeat(64 * 1024 * 1024 + 1)));
    }
    let message = match mood {
        Mood::NoKeyScans => "Firestore does not support descending key scans",
        Mood::Unindexed => {
            // The address is longer than what is shown of a message, as those of Google are.
            "The query requires an index. You can create it here: \
             https://console.firebase.google.com/v1/r/project/demo-project/firestore/indexes?create_composite=\
             ClNwcm9qZWN0cy9kZW1vLXByb2plY3QvZGF0YWJhc2VzLyhkZWZhdWx0KS9jb2xsZWN0aW9uR3JvdXBzL3Blb3BsZS9pbmRleGVzL18\
             QARoICgRuYW1lEAEaCAoEY2l0eRABGg0KCWpvaW5lZF9hdBACGgwKCF9fbmFtZV9fEAIaBQoBYRABGgUKAWIQARoFCgFjEAEaBQoBZB\
             ABGgUKAWUQARoFCgFmEAEaBQoBZxABGgUKAWgQARoFCgFpEAEaBQoBahABGgUKAWsQARoFCgFsEAE-the-end"
        }
        _ => "The request was refused.",
    };
    let message = if mood == Mood::UnindexedAtLength {
        let long = "ClNwcm9q".repeat(700);
        format!("The query requires an index: https://console.firebase.google.com/{long}")
    } else {
        message.to_owned()
    };
    let (status, name, details) = match mood {
        Mood::Answers | Mood::Breaks(_) | Mood::Garbles | Mood::Overflows => return None,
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
        Mood::Busy => (429, "RESOURCE_EXHAUSTED", json!([])),
        Mood::NoDatabase => (404, "NOT_FOUND", json!([])),
        Mood::Invalid => (400, "INVALID_ARGUMENT", json!([])),
        Mood::NoKeyScans | Mood::Unindexed | Mood::UnindexedAtLength => {
            (400, "FAILED_PRECONDITION", json!([]))
        }
    };
    let error = json!({"error": {"code": status, "status": name,
        "message": message, "details": details}});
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
        let key = (database.to_owned(), path.to_owned());
        self.named.remove(&key);
        self.held.insert(key, fields);
    }

    /// Answers the document `path` under the path `other`, or without a name, as no server should,
    /// until it is put again.
    pub fn misname(&mut self, database: &str, path: &str, other: Option<&str>) {
        let key = (database.to_owned(), path.to_owned());
        self.named.insert(key, other.map(str::to_owned));
    }

    pub fn remove(&mut self, database: &str, path: &str) {
        let key = (database.to_owned(), path.to_owned());
        self.held.remove(&key);
        self.times.remove(&key);
    }

    /// Puts `fields` in the document `path` as another client's write does: with a new update time.
    pub fn change(&mut self, database: &str, path: &str, fields: Value) {
        self.begin_change();
        self.write((database.to_owned(), path.to_owned()), fields, self.changes);
    }

    /// Counts a change, and keeps what there was before it.
    fn begin_change(&mut self) {
        self.before.push(Arc::new(Before {
            held: self.held.clone(),
            times: self.times.clone(),
        }));
        self.changes = self.changes.saturating_add(1);
    }

    /// The time of the last change, or of every read while there was none.
    fn latest(&self) -> String {
        match self.changes {
            0 => READ.to_owned(),
            change => time_of(change),
        }
    }

    /// The documents as they were at `time`; none when they are as they are now.
    fn at(&self, time: &str) -> Option<Self> {
        let micros = |time: &str| Timestamp::parse_rfc3339(time).ok().map(Timestamp::micros);
        let asked = micros(time)?;
        let changes = (0..self.changes).find(|change| {
            let read = match change {
                0 => READ.to_owned(),
                change => time_of(*change),
            };
            micros(&read) == Some(asked)
        })?;
        let before = self.before.get(usize::try_from(changes).ok()?)?;
        Some(Self {
            held: before.held.clone(),
            times: before.times.clone(),
            before: Vec::new(),
            ..self.clone()
        })
    }

    /// The fields of the document `path`, as the REST API writes them.
    #[must_use]
    pub fn fields(&self, database: &str, path: &str) -> Option<&Value> {
        self.held.get(&(database.to_owned(), path.to_owned()))
    }

    /// The update time of the document `path`.
    #[must_use]
    pub fn update_time(&self, database: &str, path: &str) -> Option<String> {
        self.fields(database, path)?;
        Some(self.time(&(database.to_owned(), path.to_owned())).1)
    }

    /// When the document `key` was created and last changed.
    fn time(&self, key: &(String, String)) -> (String, String) {
        match self.times.get(key) {
            Some((created, changed)) => (
                created.map_or_else(|| CREATED.to_owned(), time_of),
                time_of(*changed),
            ),
            None => (CREATED.to_owned(), CHANGED.to_owned()),
        }
    }

    /// Writes `fields`, unless the document holds just these.
    fn write(&mut self, key: (String, String), fields: Value, change: u32) {
        let created = match self.held.get(&key) {
            Some(held) if *held == fields => return,
            Some(_) => self.times.get(&key).and_then(|(created, _)| *created),
            None => Some(change),
        };
        self.times.insert(key.clone(), (created, change));
        self.held.insert(key, fields);
    }

    /// The answer to any request, a commit applied: its status and its body.
    pub fn serve(&mut self, path: &str, query: Option<&str>, body: &[u8]) -> (u16, String) {
        if Self::is_commit(path) {
            self.commit(path, body)
        } else {
            self.answer(path, query, body)
        }
    }

    /// Whether `path` is that of a commit, which [`Documents::commit`] answers.
    #[must_use]
    pub fn is_commit(path: &str) -> bool {
        path.ends_with("/documents:commit")
    }

    /// The answer to a commit, applied whole or not at all: its status and its body.
    pub fn commit(&mut self, path: &str, body: &[u8]) -> (u16, String) {
        if let Some(refused) = refusal(self.mood, "datastore.entities.update") {
            return refused;
        }
        let name = path.split("/documents").next().unwrap_or_default();
        let name = decoded(name.trim_start_matches("/v1/"));
        let refused = |(status, error): (u16, &str)| {
            let error = json!({"error": {"code": status, "status": error,
                "message": "The commit was refused."}});
            (status, error.to_string())
        };
        let body: Value = serde_json::from_slice(body).unwrap_or_default();
        let writes = match body.get("writes").and_then(Value::as_array) {
            Some(writes) if !writes.is_empty() => writes,
            _ => return refused(INVALID),
        };
        let mut after = self.clone();
        after.begin_change();
        let mut results = Vec::new();
        for write in writes {
            match after.apply(&name, write) {
                Ok(result) => results.push(result),
                Err(error) => return refused(error),
            }
        }
        *self = after;
        let answer = json!({"writeResults": results, "commitTime": time_of(self.changes)});
        (200, answer.to_string())
    }

    /// Applies one write to the database `name`, or says how it is refused.
    fn apply(&mut self, name: &str, write: &Value) -> Result<Value, (u16, &'static str)> {
        let known = ["update", "updateMask", "currentDocument", "delete"];
        let members = write.as_object().ok_or(INVALID)?;
        if members.keys().any(|name| !known.contains(&name.as_str())) {
            return Err(INVALID);
        }
        let update = write.get("update");
        if update.is_some() == write.get("delete").is_some() {
            return Err(INVALID);
        }
        let named = update
            .and_then(|update| update.get("name"))
            .or_else(|| write.get("delete"))
            .and_then(Value::as_str)
            .ok_or(INVALID)?;
        let path = named
            .strip_prefix(&format!("{name}/documents/"))
            .ok_or(INVALID)?;
        let database = name.rsplit('/').next().unwrap_or_default();
        let key = (database.to_owned(), path.to_owned());
        let held = self.held.get(&key);
        if let Some(current) = write.get("currentDocument") {
            let time = current.get("updateTime").and_then(Value::as_str);
            match (current.get("exists").and_then(Value::as_bool), time, held) {
                (Some(true), None, Some(_)) | (Some(false), None, None) => {}
                (Some(true), None, None) => return Err((404, "NOT_FOUND")),
                (Some(false), None, Some(_)) => return Err((409, "ALREADY_EXISTS")),
                (None, Some(time), Some(_)) if self.time(&key).1 == time => {}
                (None, Some(_), _) => return Err((400, "FAILED_PRECONDITION")),
                _ => return Err(INVALID),
            }
        }
        let Some(update) = update else {
            self.held.remove(&key);
            self.times.remove(&key);
            return Ok(json!({}));
        };
        let mut body = update.get("fields").cloned().unwrap_or_else(|| json!({}));
        without_negative_zero(&mut body);
        let fields = match write.get("updateMask") {
            None => body,
            Some(mask) => {
                let paths = mask.get("fieldPaths").and_then(Value::as_array);
                let mask = paths
                    .into_iter()
                    .flatten()
                    .map(|path| FieldPath::parse(path.as_str()?).ok())
                    .collect::<Option<Vec<FieldPath>>>()
                    .ok_or(INVALID)?;
                if mask.is_empty() || overlap(&mask) || exceeds(&body, &mask, &[]) {
                    return Err(INVALID);
                }
                let mut fields = held.cloned().unwrap_or_else(|| json!({}));
                for path in mask {
                    let value = rest_value(&body, path.segments()).cloned();
                    set_rest_value(&mut fields, path.segments(), value);
                }
                fields
            }
        };
        if !stores(name, path, &fields) {
            return Err(INVALID);
        }
        self.write(key.clone(), fields, self.changes);
        Ok(json!({"updateTime": self.time(&key).1}))
    }

    /// The answer to a request: its status and its body.
    #[must_use]
    pub fn answer(&self, path: &str, query: Option<&str>, body: &[u8]) -> (u16, String) {
        if path.ends_with("/databases") {
            return refusal(self.listing, "datastore.databases.list")
                .unwrap_or_else(|| (200, json!({"databases": self.databases}).to_string()));
        }
        let Some((name, rest)) = path.split_once("/documents") else {
            return (200, String::from("{}"));
        };
        let name = &decoded(name.trim_start_matches("/v1/"));
        let database = name.rsplit('/').next().unwrap_or_default();
        // An ID can hold a colon, which is `%3A` until here.
        let (parent, verb) = rest.rsplit_once(':').unwrap_or((rest, ""));
        let parent = &decoded(parent.trim_start_matches('/'));
        let permission = if verb == "batchGet" {
            "datastore.entities.get"
        } else {
            "datastore.entities.list"
        };
        if let Some(refused) = refusal(self.mood, permission) {
            return refused;
        }
        let body: Value = serde_json::from_slice(body).unwrap_or_default();
        let time = body.get("readTime").and_then(Value::as_str);
        let earlier = time.and_then(|time| self.at(time));
        let place = Place {
            held: earlier.as_ref().unwrap_or(self),
            name,
            database,
        };
        let answer = match verb {
            "listCollectionIds" => place.collections(parent, &body),
            "batchGet" => place.get(&body, time),
            "runQuery" | "runAggregationQuery" => match place.asked(parent, &body) {
                Some(query) if verb == "runQuery" => place.query(&query, time),
                Some(query) => place.aggregate(&query, &body),
                None => return refusal(Mood::Invalid, permission).unwrap_or_default(),
            },
            _ => place.list(parent, query.unwrap_or_default()),
        };
        (200, answer.to_string())
    }
}

/// A part of an address with each `%XX` as the byte it stands for, once.
fn decoded(text: &str) -> String {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((first, after)) = rest.split_first() {
        let hex = after
            .get(..2)
            .filter(|hex| *first == b'%' && hex.iter().all(u8::is_ascii_hexdigit));
        let hex = hex.and_then(|hex| std::str::from_utf8(hex).ok());
        let byte = hex.and_then(|hex| u8::from_str_radix(hex, 16).ok());
        bytes.push(byte.unwrap_or(*first));
        rest = byte.and_then(|_| after.get(2..)).unwrap_or(after);
    }
    String::from_utf8_lossy(&bytes).into_owned()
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
        let key = (self.database.to_owned(), path.to_owned());
        let (created, changed) = self.held.time(&key);
        let mut written = json!({"name": format!("{}/documents/{path}", self.name),
            "fields": fields, "createTime": created, "updateTime": changed});
        if let Some(members) = written.as_object_mut().filter(|_| self.held.undated) {
            members.remove("updateTime");
        }
        if let (Some(other), Some(members)) = (self.held.named.get(&key), written.as_object_mut()) {
            members.remove("name");
            if let Some(other) = other {
                let name = format!("{}/documents/{other}", self.name);
                members.insert("name".to_owned(), name.into());
            }
        }
        written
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

    fn get(&self, body: &Value, time: Option<&str>) -> Value {
        let read = time.map_or_else(|| self.held.latest(), str::to_owned);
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
                        json!({"found": self.written(path, fields), "readTime": read})
                    }
                    None => json!({"missing": name, "readTime": read}),
                }
            })
            .collect()
    }

    /// The query that `body` asks below `parent`.
    fn asked(&self, parent: &str, body: &Value) -> Option<Query> {
        let query = body
            .get("structuredQuery")
            .or_else(|| body.pointer("/structuredAggregationQuery/structuredQuery"))?;
        let parent = [self.name, "documents", parent].join("/");
        let text = json!({"structuredQuery": query, "parent": parent.trim_end_matches('/')});
        read_pasted(text.to_string().as_bytes(), &self.this()?).ok()
    }

    fn this(&self) -> Option<DatabaseName> {
        let project = self.name.split('/').nth(1)?;
        DatabaseName::new(project, self.database)
    }

    /// The documents that match `query`, in its order, all of them that its limit leaves.
    fn found(&self, query: &Query) -> Vec<Document> {
        let Some(this) = self.this() else {
            return Vec::new();
        };
        let mut orders = query.orders.clone();
        orders.extend(document_name_field().map(|name| Order::new(name, Direction::Ascending)));
        let parent = query.target.parent_text();
        let compare = |held: Option<&Held>, other: Option<&Held>, order: &Order| {
            let (Some(held), Some(other)) = (held, other) else {
                return Ordering::Equal;
            };
            match order.direction {
                Direction::Ascending => compare_values(held, other),
                Direction::Descending => compare_values(other, held),
            }
        };
        let against = |document: &Document, cursor: &Cursor| {
            let values = cursor.values.iter().zip(&orders);
            values
                .map(|(value, order)| {
                    let held = field_value(document, &order.field, &this);
                    compare(held.as_deref(), value.value(), order)
                })
                .find(|order| *order != Ordering::Equal)
                .unwrap_or(Ordering::Equal)
        };
        let mut found: Vec<Document> =
            self.documents()
                .filter_map(|(path, fields)| {
                    let (above, _) = path.rsplit_once('/')?;
                    let (above, id) = above.rsplit_once('/').unwrap_or(("", above));
                    let below = if query.target.all_descendants {
                        parent.is_empty() || format!("{above}/").starts_with(&format!("{parent}/"))
                    } else {
                        above == parent
                    };
                    (below && id == query.target.collection_id).then_some(())?;
                    held(path, fields)
                })
                .filter(|document| {
                    let matches = query.filter.as_ref();
                    matches.is_none_or(|filter| filter_matches(filter, document, &this))
                        && orders
                            .iter()
                            .all(|order| field_value(document, &order.field, &this).is_some())
                        && query.start_at.as_ref().is_none_or(|cursor| {
                            match against(document, cursor) {
                                Ordering::Greater => true,
                                Ordering::Equal => cursor.before,
                                Ordering::Less => false,
                            }
                        })
                        && query.end_at.as_ref().is_none_or(|cursor| {
                            match against(document, cursor) {
                                Ordering::Less => true,
                                Ordering::Equal => !cursor.before,
                                Ordering::Greater => false,
                            }
                        })
                })
                .collect();
        found.sort_by(|left, right| {
            let mut each = orders.iter().map(|order| {
                let (left, right) = (
                    field_value(left, &order.field, &this),
                    field_value(right, &order.field, &this),
                );
                compare(left.as_deref(), right.as_deref(), order)
            });
            each.find(|order| *order != Ordering::Equal)
                .unwrap_or(Ordering::Equal)
        });
        let number = |number: Option<u32>| number.and_then(|it| usize::try_from(it).ok());
        found
            .into_iter()
            .skip(number(query.offset).unwrap_or(0))
            .take(number(query.limit).unwrap_or(usize::MAX))
            .collect()
    }

    /// The documents that `query` finds, read at `time` when the request names one.
    fn query(&self, query: &Query, time: Option<&str>) -> Value {
        let fields: BTreeMap<&str, &Value> = self.documents().collect();
        let latest = self.held.latest();
        let own = self.held.queried_at.as_deref();
        let read = time.or(own).unwrap_or(&latest);
        let mut answers: Vec<Value> = self
            .found(query)
            .iter()
            .filter_map(|document| {
                let path = document.path.format();
                let whole = *fields.get(path.as_str())?;
                let whole = query
                    .projected_fields()
                    .map_or_else(|| whole.clone(), |asked| projected(whole, asked));
                Some(json!({"document": self.written(&path, &whole), "readTime": read}))
            })
            .collect();
        if let Mood::Breaks(after) = self.held.mood {
            answers.truncate(after);
            answers.push(json!({"error": {"code": 503, "status": "UNAVAILABLE",
                "message": "The stream broke off."}}));
        } else if answers.is_empty() {
            answers.push(json!({"readTime": read}));
        }
        answers.into()
    }

    fn aggregate(&self, query: &Query, body: &Value) -> Value {
        let found = self.found(query);
        let asked = body
            .pointer("/structuredAggregationQuery/aggregations")
            .and_then(Value::as_array);
        let mut fields = serde_json::Map::new();
        let mut unnamed: usize = 0;
        for aggregation in asked.into_iter().flatten() {
            let of = ["sum", "avg"].into_iter().find_map(|name| {
                let field = aggregation.pointer(&format!("/{name}/field/fieldPath"))?;
                Some((name, field.as_str()?))
            });
            let value = match of {
                None => json!({"integerValue": found.len().to_string()}),
                Some((name, field)) => {
                    let numbers: Vec<f64> = found
                        .iter()
                        .filter_map(|document| match value_at(&document.fields, field)? {
                            Held::Integer(number) => number.to_string().parse().ok(),
                            Held::Double(number) => Some(*number),
                            _ => None,
                        })
                        .collect();
                    let sum: f64 = numbers.iter().sum();
                    match (name, numbers.len().to_string().parse::<f64>()) {
                        ("sum", _) => json!({"integerValue": sum.to_string()}),
                        (_, Ok(count)) if count > 0.0 => json!({"doubleValue": sum / count}),
                        _ => json!({"nullValue": null}),
                    }
                }
            };
            // Those without a name are numbered (KC-534).
            let alias = match aggregation.get("alias").and_then(Value::as_str) {
                Some(alias) => alias.to_owned(),
                None => {
                    unnamed = unnamed.saturating_add(1);
                    format!("field_{unnamed}")
                }
            };
            fields.insert(alias, value);
        }
        json!([{"result": {"aggregateFields": fields}, "readTime": READ}])
    }
}

/// The value of the field `path`, whose names need no quotes.
fn value_at<'a>(fields: &'a firecraft_model::firestore::Map, path: &str) -> Option<&'a Held> {
    match path.split_once('.') {
        None => fields.get(path),
        Some((first, rest)) => match fields.get(first)? {
            Held::Map(inner) => value_at(inner, rest),
            _ => None,
        },
    }
}

/// The document at `path` as the model holds it.
fn held(path: &str, fields: &Value) -> Option<Document> {
    let limits = Limits {
        max_bytes: usize::MAX,
        max_depth: 64,
    };
    let fields = read(fields.to_string().as_bytes(), limits).ok()?;
    Some(Document {
        path: DocumentPath::from_text(path)?,
        // A value of a kind that the model does not know matches nothing.
        fields: rest::read_fields(&fields).unwrap_or_default(),
        create_time: None,
        update_time: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const COMMIT: &str = "/v1/projects/demo-project/databases/(default)/documents:commit";
    const NAME: &str = "projects/demo-project/databases/(default)/documents/users/alice";

    fn held() -> Documents {
        let mut documents = Documents::new();
        documents.put(
            "(default)",
            "users/alice",
            json!({"a": {"mapValue": {"fields": {"b": {"integerValue": "1"}}}}}),
        );
        documents
    }

    fn update(fields: &Value, mask: Option<&[&str]>) -> Value {
        let mut write = json!({"update": {"name": NAME, "fields": fields}});
        if let Some(mask) = mask {
            write["updateMask"] = json!({"fieldPaths": mask});
        }
        write
    }

    #[test]
    fn ids_are_read_from_an_address_as_they_were_sent() {
        crate::covers!("QA-057");
        let base = "/v1/projects/demo-project/databases/%28default%29/documents";
        for (id, sent) in [
            ("a b", "a%20b"),
            ("50%", "50%25"),
            ("%41", "%2541"),
            ("ñ:1", "%C3%B1%3A1"),
        ] {
            let mut documents = Documents::new();
            documents.put("(default)", &format!("users/{id}/orders/o1"), json!({}));
            let ask =
                |rest: &str| documents.answer(&format!("{base}/users/{sent}{rest}"), None, b"{}");
            let (_, names) = ask(":listCollectionIds");
            assert!(names.contains("orders"), "{id}: {names}");
            let (_, listed) = ask("/orders");
            assert!(
                listed.contains(&format!("users/{id}/orders/o1")),
                "{id}: {listed}"
            );
        }
    }

    #[test]
    fn a_commit_that_is_not_well_formed_changes_nothing() {
        crate::covers!("QA-057");
        let one = json!({"integerValue": "2"});
        let writes = [
            (
                "both",
                json!({"update": {"name": NAME, "fields": {}}, "delete": NAME}),
            ),
            ("neither", json!({"currentDocument": {"exists": true}})),
            ("an empty mask", update(&json!({}), Some(&[]))),
            (
                "a path twice",
                update(&json!({"x": one}), Some(&["x", "x"])),
            ),
            (
                "a path below another",
                update(
                    &json!({"a": {"mapValue": {"fields": {"b": one}}}}),
                    Some(&["a", "a.b"]),
                ),
            ),
            (
                "a field beside the mask",
                update(&json!({"x": one, "y": one}), Some(&["x"])),
            ),
            (
                "a field beside the mask in a map",
                update(
                    &json!({"a": {"mapValue": {"fields": {"b": one, "c": one}}}}),
                    Some(&["a.b"]),
                ),
            ),
            (
                "a kind there is not",
                update(&json!({"x": {"wrongValue": 1}}), None),
            ),
            (
                "an array in an array",
                update(
                    &json!({"x": {"arrayValue": {"values": [{"arrayValue": {}}]}}}),
                    None,
                ),
            ),
            ("a reserved name", update(&json!({"__x__": one}), None)),
        ];
        let mut bodies: Vec<(&str, String)> = writes
            .into_iter()
            .map(|(why, write)| (why, json!({"writes": [write]}).to_string()))
            .collect();
        bodies.push(("no JSON", String::from("{")));
        bodies.push(("no writes", String::from("{}")));
        for (why, body) in bodies {
            let mut documents = held();
            let (status, answer) = documents.commit(COMMIT, body.as_bytes());
            assert_eq!(status, 400, "{why}");
            assert!(answer.contains("INVALID_ARGUMENT"), "{why}");
            assert_eq!(documents.held, held().held, "{why}");
        }
        let mut documents = held();
        let good = update(
            &json!({"a": {"mapValue": {"fields": {"b": one}}}}),
            Some(&["a.b", "y"]),
        );
        let body = json!({"writes": [good]}).to_string();
        assert_eq!(documents.commit(COMMIT, body.as_bytes()).0, 200);
    }

    #[test]
    fn a_negative_zero_is_answered_as_zero() {
        crate::covers!("QA-057");
        let mut documents = held();
        let body = format!(
            r#"{{"writes":[{{"update":{{"name":"{NAME}","fields":{{"n":{{"doubleValue":-0}},
            "l":{{"arrayValue":{{"values":[{{"doubleValue":-0.0}}]}}}}}}}}}}]}}"#
        );
        assert_eq!(documents.commit(COMMIT, body.as_bytes()).0, 200);
        let fields = documents.fields("(default)", "users/alice").unwrap();
        assert!(!fields.to_string().contains("-0"), "{fields}");
    }

    #[test]
    fn a_query_at_an_earlier_time_finds_what_there_was() {
        crate::covers!("QA-057");
        let mut documents = held();
        let read = |documents: &Documents, time: Option<&str>| {
            let mut body = json!({"structuredQuery": {"from": [{"collectionId": "users"}]}});
            if let Some(time) = time {
                body["readTime"] = time.into();
            }
            let path = COMMIT.replace(":commit", ":runQuery");
            let (status, answer) = documents.answer(&path, None, body.to_string().as_bytes());
            assert_eq!(status, 200, "{answer}");
            let answer: Value = serde_json::from_str(&answer).unwrap();
            let time = answer[0]["readTime"].as_str().unwrap().to_owned();
            (time, answer.to_string().matches("updateTime").count())
        };
        let first = read(&documents, None);
        documents.change("(default)", "users/bob", json!({}));
        let second = read(&documents, None);
        let gone = json!({"writes": [{"delete": NAME}, {"delete": NAME.replace("alice", "bob")}]});
        let (status, _) = documents.commit(COMMIT, gone.to_string().as_bytes());
        assert_eq!((status, first.1, second.1), (200, 1, 2));
        assert_eq!(read(&documents, None).1, 0);
        // However the time is written.
        assert_eq!(read(&documents, Some("2026-12-19T00:00:00.000000Z")).1, 1);
        for then in [first, second] {
            assert_eq!(read(&documents, Some(&then.0)), then);
        }
    }
}
