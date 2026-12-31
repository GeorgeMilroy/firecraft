//! The connections of a settings file in the import dialog of Settings → Data (LOC-040, LOC-041,
//! LOC-045, SEC-065).
//!
//! Each connection of the file is listed with its name, project, sign-in method and environment
//! tag, and one that would be added with each emulator address it names (CON-035). The user chooses what happens to each: **Add** or **Skip** for one that is not saved here,
//! **Skip**, **Replace** or **Add as a copy** for one that is. Nothing is chosen at first, and
//! the import waits until every listed connection has a choice. A replace lists each difference,
//! and each change that must be confirmed on its own (other emulator hosts, another environment
//! tag, read-only turned on or off, a dropped link to the credential) is a box to tick, in words.
//!
//! A connection comes without its credential: added or copied, it asks for it before it can send
//! a request (LOC-041).

use std::collections::{BTreeMap, BTreeSet};

use firecraft_engine::commands::settings::{
    Choice, ConnectionChoice, ConnectionImport, ImportOutput,
};
use firecraft_engine::connections::transfer::{
    Difference, FileEmulator, FileMethod, FileQuotaProject, FileResourceKind, FileService, FileTag,
    Member, ResourceNamed,
};
use firecraft_engine::connections::view::{MethodName, Shown, Tag};
use firecraft_i18n::tr;
use firecraft_model::outside::SHOWN_CHARACTERS;

use super::connections::{first_of, some_of};
use super::data::family_name;
use crate::status::Environment;
use crate::tokens::data::{LISTED_CHARACTERS, NAMES_AT_ONCE};
use crate::wire;

/// What the user chose for the connections of a file, kept while the dialog is open.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Picks {
    /// The choice for each connection, by ID; none until the user makes one.
    choices: BTreeMap<String, Choice>,
    /// The confirmation keys of the changes the user ticked.
    confirmed: BTreeSet<String>,
    /// How many names are shown of each list that a line has no room for, by the list's key.
    listed: BTreeMap<String, usize>,
}

impl Picks {
    /// The choice made for the connection `id`.
    pub fn chosen(&self, id: &str) -> Option<Choice> {
        self.choices.get(id).copied()
    }

    /// Chooses `choice` for the connection `id`.
    pub fn choose(&mut self, id: &str, choice: Choice) {
        self.choices.insert(id.to_owned(), choice);
    }

    /// Whether the confirmation `key` is ticked.
    pub fn is_confirmed(&self, key: &str) -> bool {
        self.confirmed.contains(key)
    }

    /// Ticks or clears the confirmation `key`.
    pub fn confirm(&mut self, key: &str, on: bool) {
        if on {
            self.confirmed.insert(key.to_owned());
        } else {
            self.confirmed.remove(key);
        }
    }

    /// How many names of `names` are shown below its line; none until the user asks for them.
    pub fn listed(&self, names: &Names) -> usize {
        let listed = self.listed.get(&names.key).copied().unwrap_or_default();
        listed.min(names.count())
    }

    /// Shows the next of the `count` names of the list `key`, or none once all of them are shown.
    pub fn list_more(&mut self, key: &str, count: usize) {
        let listed = self.listed.entry(key.to_owned()).or_default();
        *listed = if *listed < count {
            listed.saturating_add(NAMES_AT_ONCE)
        } else {
            0
        };
    }

    /// What the button below the line of `names` does.
    pub fn list_words(&self, names: &Names) -> String {
        let (listed, count) = (self.listed(names), names.count());
        let next = listed.saturating_add(NAMES_AT_ONCE);
        match (names.is_added, listed == count, next < count) {
            (true, true, _) => tr!("Hide the names of what is added"),
            (false, true, _) => tr!("Hide the names of what is taken away"),
            (true, _, true) => tr!(
                one: "Show {next} of {count} that is added",
                other: "Show {next} of {count} that are added",
                count = count,
                next = next,
            ),
            (false, _, true) => tr!(
                one: "Show {next} of {count} that is taken away",
                other: "Show {next} of {count} that are taken away",
                count = count,
                next = next,
            ),
            (true, ..) => tr!(
                one: "Show the {count} that is added",
                other: "Show all {count} that are added",
                count = count,
            ),
            (false, ..) => tr!(
                one: "Show the {count} that is taken away",
                other: "Show all {count} that are taken away",
                count = count,
            ),
        }
    }

    /// The name of that button for assistive technology: its words, and which list it is of, for
    /// several may have the same words (UX-120).
    pub fn list_name(&self, names: &Names) -> String {
        tr!(
            "{action}: {setting}, {connection}",
            action = self.list_words(names),
            setting = names.setting,
            connection = names.connection,
        )
    }

    /// How many connections of `review` have no choice yet. One this platform cannot use takes
    /// none: it is left out, and says why.
    pub fn unchosen(&self, review: &ImportOutput) -> usize {
        review
            .connections
            .iter()
            .filter(|connection| {
                connection.unusable.is_none() && self.chosen(&connection.id).is_none()
            })
            .count()
    }

    /// How many changes of the connections chosen to be replaced are still to be confirmed.
    pub fn unconfirmed(&self, review: &ImportOutput) -> usize {
        self.required(review)
            .filter(|key| !self.confirmed.contains(*key))
            .count()
    }

    /// How many connections the import adds, copies or replaces.
    pub fn changes(&self, review: &ImportOutput) -> usize {
        review
            .connections
            .iter()
            .filter(|connection| {
                self.chosen(&connection.id)
                    .is_some_and(|choice| choice != Choice::Skip)
            })
            .count()
    }

    /// The choices to send, in the file's order. A copy is named so that it says it is one.
    pub fn choices(&self, review: &ImportOutput) -> Vec<ConnectionChoice> {
        review
            .connections
            .iter()
            .filter_map(|connection| {
                let choice = self.chosen(&connection.id)?;
                Some(ConnectionChoice {
                    id: connection.id.clone(),
                    choice,
                    name: (choice == Choice::Copy).then(|| copy_name(connection)),
                })
            })
            .collect()
    }

    /// The confirmations to send: those the replaces chosen need and the user ticked.
    pub fn confirmed(&self, review: &ImportOutput) -> Vec<String> {
        self.required(review)
            .filter(|key| self.confirmed.contains(*key))
            .cloned()
            .collect()
    }

    /// The confirmation keys of every connection chosen to be replaced.
    pub fn required<'a>(
        &'a self,
        review: &'a ImportOutput,
    ) -> impl Iterator<Item = &'a String> + 'a {
        review
            .connections
            .iter()
            .filter(|connection| self.chosen(&connection.id) == Some(Choice::Replace))
            .flat_map(required)
    }
}

/// The confirmation keys a replace of `connection` needs.
pub fn required(connection: &ConnectionImport) -> impl Iterator<Item = &String> {
    connection
        .differences
        .iter()
        .filter_map(|difference| difference.confirm.as_ref())
        .chain(connection.drops_credential.as_ref())
}

/// The name of a copy of `connection`: no longer than a name may be (SEC-128), so of a long one
/// only the start is taken.
pub fn copy_name(connection: &ConnectionImport) -> String {
    let copy_of = |name: &str| tr!("{name} (copy)", name = name);
    // Two spaces in a row are refused, and the words added begin with one.
    let name = connection.name.shown.trim_end();
    let whole = copy_of(name);
    let over = whole.chars().count().saturating_sub(SHOWN_CHARACTERS);
    if over == 0 {
        return whole;
    }
    // One less, for the ellipsis.
    let kept = name.chars().count().saturating_sub(over.saturating_add(1));
    let start: String = name.chars().take(kept).collect();
    copy_of(&format!("{start}…"))
}

/// A choice, in words.
pub fn choice_words(choice: Choice) -> String {
    match choice {
        Choice::Add => tr!("Add"),
        Choice::Skip => tr!("Skip"),
        Choice::Replace => tr!("Replace"),
        Choice::Copy => tr!("Add as a copy"),
    }
}

/// How a connection signs in, in words.
pub fn method_words(method: MethodName) -> String {
    match method {
        MethodName::ServiceAccountKey => tr!("Service account key"),
        MethodName::Gcloud => tr!("Google Cloud CLI"),
        MethodName::PastedToken => tr!("Pasted access token"),
        MethodName::Emulator => tr!("Emulators"),
        MethodName::GoogleSignIn => tr!("Google sign-in"),
    }
}

pub const fn method_of(method: FileMethod) -> MethodName {
    match method {
        FileMethod::ServiceAccountKey => MethodName::ServiceAccountKey,
        FileMethod::Gcloud => MethodName::Gcloud,
        FileMethod::PastedToken => MethodName::PastedToken,
        FileMethod::Emulator => MethodName::Emulator,
        FileMethod::GoogleSignIn => MethodName::GoogleSignIn,
    }
}

pub const fn environment_of(tag: Tag) -> Environment {
    match tag {
        Tag::Production => Environment::Production,
        Tag::Staging => Environment::Staging,
        Tag::Development => Environment::Development,
        Tag::Local => Environment::Local,
    }
}

pub const fn file_environment(tag: FileTag) -> Environment {
    match tag {
        FileTag::Production => Environment::Production,
        FileTag::Staging => Environment::Staging,
        FileTag::Development => Environment::Development,
        FileTag::Local => Environment::Local,
    }
}

pub fn service_words(service: FileService) -> String {
    match service {
        FileService::Firestore => tr!("Firestore"),
        FileService::Authentication => tr!("Authentication"),
        FileService::RealtimeDatabase => tr!("Realtime Database"),
        FileService::CloudStorage => tr!("Cloud Storage"),
    }
}

/// What a connection added without its credential needs before it can send a request
/// (LOC-041).
pub fn needs_words(method: MethodName) -> String {
    match method {
        MethodName::ServiceAccountKey => {
            tr!("It comes without its key: give it the key file again before it can be used.")
        }
        MethodName::Gcloud => tr!(
            "It comes without the Google Cloud CLI's location: confirm the location before it \
             can be used."
        ),
        MethodName::PastedToken => {
            tr!("It comes without a token: paste one before it can be used.")
        }
        MethodName::GoogleSignIn => tr!(
            "It comes without its sign-in: supply its OAuth client and sign in before it can be \
             used."
        ),
        MethodName::Emulator => tr!("It needs no credential: emulators take none."),
    }
}

/// Why this platform cannot use a connection of the file, from the code of the check it fails
/// here, in words: it is left out.
pub fn unusable_words(code: &str) -> String {
    if code == wire!("clients.emulator_address_remote_desktop_only") {
        tr!(
            "This connection uses an emulator on another computer, which a web page cannot \
             reach, so it is left out. The desktop app can import it."
        )
    } else if code == wire!("egress.emulator_hosts_fixed") {
        tr!(
            "This connection uses an emulator on another computer, which this copy of FireCraft \
             does not reach, so it is left out."
        )
    } else {
        tr!(
            "This connection cannot be used here (code {code}), so it is left out.",
            code = code
        )
    }
}

/// Why a saved connection cannot be replaced by the file's, which leads to another project, or to an
/// emulator in place of the real project or the other way round; nothing where it can (LOC-041).
#[must_use]
pub fn not_replaced(connection: &ConnectionImport) -> Option<String> {
    connection.names_not_used.map(|kind| {
        tr!(
            "It cannot replace the saved connection: it leads to another project, or to an emulator \
             in place of the real project or the other way round, and this version does not use what \
             must be removed then, as it is stored: {kind}.",
            kind = family_name(kind)
        )
    })
}

/// A member of a connection, in words.
pub fn member_words(member: Member) -> String {
    match member {
        Member::Name => tr!("Name"),
        Member::ProjectId => tr!("Project ID"),
        Member::Method => tr!("Sign-in method"),
        Member::Environment => tr!("Environment"),
        Member::ReadOnly => tr!("Read-only"),
        Member::Principal => tr!("Account"),
        Member::PrincipalLabel => tr!("Account label"),
        Member::QuotaProject => tr!("Quota project"),
        Member::Emulators => tr!("Emulator addresses"),
        Member::Group => tr!("Group"),
        Member::Colour => tr!("Colour"),
        Member::Notes => tr!("Notes"),
        Member::DefaultDatabase => tr!("Default database"),
        Member::RequestConcurrency => tr!("Requests at once"),
        Member::ProjectNumber => tr!("Project number"),
        Member::AddedResources => tr!("Resources added by hand"),
        Member::ResourceSet => tr!("Resource set"),
        Member::ReadOnlyResources => tr!("Read-only resources"),
        Member::SkipSingleConfirmation => tr!("Skip of single confirmations"),
        Member::AutomaticCounts => tr!("Automatic counts"),
    }
}

/// One value of a difference in words: the saved one, or the file's. Text from the file is
/// shown cleaned and cut (SEC-128).
pub fn value_words(difference: &Difference, file: bool) -> String {
    // The saved value, or the file's, read as the member's type.
    macro_rules! read {
        ($kind:ty) => {
            if file {
                difference.file_as::<$kind>()
            } else {
                difference.saved_as::<$kind>()
            }
        };
    }
    let none = tr!("none");
    let text =
        |value: Option<String>| value.map_or_else(|| none.clone(), |raw| Shown::of(&raw).shown);
    match difference.member {
        Member::Method => {
            read!(FileMethod).map_or_else(|| none.clone(), |method| method_words(method_of(method)))
        }
        Member::Environment => {
            read!(FileTag).map_or_else(|| none.clone(), |tag| file_environment(tag).name())
        }
        Member::ReadOnly | Member::SkipSingleConfirmation | Member::AutomaticCounts => {
            match read!(bool) {
                Some(true) => tr!("Yes"),
                Some(false) => tr!("No"),
                None => none.clone(),
            }
        }
        Member::QuotaProject => match read!(FileQuotaProject) {
            Some(FileQuotaProject::ConnectionProject) => tr!("the connection's project"),
            Some(FileQuotaProject::Project { project_id }) => Shown::of(&project_id).shown,
            Some(FileQuotaProject::None) | None => none.clone(),
        },
        Member::Emulators => {
            let emulators = emulators(difference, file);
            if emulators.is_empty() {
                none
            } else {
                some_of(&emulators)
            }
        }
        Member::Colour | Member::RequestConcurrency => {
            read!(u64).map_or_else(|| none.clone(), |number| number.to_string())
        }
        Member::AddedResources | Member::ReadOnlyResources | Member::ResourceSet => {
            names(&difference.resources(file)).unwrap_or(none)
        }
        Member::ProjectNumber
        | Member::Name
        | Member::ProjectId
        | Member::Principal
        | Member::PrincipalLabel
        | Member::Group
        | Member::Notes
        | Member::DefaultDatabase => text(read!(String)),
    }
}

/// The emulators that the file names, or the saved connection, each with its address. An address
/// is whole however long it is, for its end says whose computer it is; its form was checked.
fn emulators(difference: &Difference, file: bool) -> Vec<String> {
    if difference.member != Member::Emulators {
        return Vec::new();
    }
    let emulators: Option<Vec<FileEmulator>> = if file {
        difference.file_as()
    } else {
        difference.saved_as()
    };
    let words = |emulator: FileEmulator| {
        tr!(
            "{service} at {address}",
            service = service_words(emulator.service),
            address = Shown::of(&emulator.address).details
        )
    };
    emulators.into_iter().flatten().map(words).collect()
}

/// A resource with its kind, for two of different kinds may have the same name. The name is cleaned,
/// and cut unless it is `whole` (SEC-128).
fn named(resource: &ResourceNamed, whole: bool) -> String {
    let name = Shown::of(resource.name);
    let name = if whole { name.details } else { name.shown };
    match resource.kind {
        FileResourceKind::FirestoreDatabase => tr!("Firestore database {name}", name = name),
        FileResourceKind::DatabaseInstance => tr!("Realtime Database {name}", name = name),
        FileResourceKind::Bucket => tr!("bucket {name}", name = name),
    }
}

/// The names of `resources`, as many as a line has room for and how many more there are; `None`
/// when there is none.
fn names(resources: &[ResourceNamed]) -> Option<String> {
    // A line has no room for more of them, however short they are.
    let first = resources.iter().take(LISTED_CHARACTERS);
    let first: Vec<String> = first.map(|it| named(it, false)).collect();
    (!first.is_empty()).then(|| first_of(&first, resources.len()))
}

/// The resources that a line names only in part, all of which the user can have shown before the
/// change is confirmed (SEC-065).
pub struct Names<'a> {
    /// Tells the list from the others of the dialog.
    pub key: String,
    /// What names them, in words, and the connection, by the name that the dialog gives it.
    setting: String,
    connection: &'a str,
    /// Whether they are added, or else taken away.
    is_added: bool,
    resources: Vec<ResourceNamed<'a>>,
}

impl Names<'_> {
    /// How many there are.
    #[must_use]
    pub fn count(&self) -> usize {
        self.resources.len()
    }

    /// The first `count` of them, each whole.
    pub fn first(&self, count: usize) -> impl Iterator<Item = String> {
        self.resources.iter().take(count).map(|it| named(it, true))
    }
}

/// A line that says what a replace changes.
pub struct Line<'a> {
    pub words: String,
    /// All the names, when the line has no room for each of them.
    pub names: Option<Names<'a>>,
}

impl From<String> for Line<'_> {
    fn from(words: String) -> Self {
        Self { words, names: None }
    }
}

/// What of the saved connection `id`, which the dialog calls `name`, `difference` changes, in lines. Of a list of resources that is
/// what is added to it and what is taken away: those that stay would hide it. What weakens the
/// protection stands first: the read-only marks that are taken away, and the resources that are
/// added to those that may be used.
pub fn difference_lines<'a>(id: &str, name: &'a str, difference: &'a Difference) -> Vec<Line<'a>> {
    let setting = member_words(difference.member);
    let [saved, file] = [false, true].map(|file| difference.resources(file));
    // A file may name any number of them.
    let but = |these: &[ResourceNamed<'a>], those: &[ResourceNamed<'a>], is_added: bool| {
        let those: BTreeSet<_> = those.iter().collect();
        let others = these.iter().filter(|it| !those.contains(it));
        let resources: Vec<_> = others.copied().collect();
        let listed = names(&resources)?;
        let words = if is_added {
            tr!(
                "{setting}, added: {names}",
                setting = setting,
                names = listed
            )
        } else {
            tr!(
                "{setting}, taken away: {names}",
                setting = setting,
                names = listed
            )
        };
        let all = resources.iter().take(LISTED_CHARACTERS);
        let all = all.map(|it| named(it, true)).collect::<Vec<_>>();
        let is_whole = listed == all.join(", ");
        let names = (!is_whole).then(|| Names {
            key: format!("{id}:{:?}:{is_added}", difference.member),
            setting: setting.clone(),
            connection: name,
            is_added,
            resources,
        });
        Some(Line { words, names })
    };
    let added = but(&file, &saved, true);
    let removed = but(&saved, &file, false);
    let (first, second) = if difference.member == Member::ReadOnlyResources {
        (removed, added)
    } else {
        (added, removed)
    };
    let changed: Vec<Line> = first.into_iter().chain(second).collect();
    if !changed.is_empty() {
        return changed;
    }
    let [saved, file] = [false, true].map(|file| emulators(difference, file));
    let all = saved.iter().chain(&file);
    if all.map(|one| one.chars().count()).sum::<usize>() > LISTED_CHARACTERS {
        // Each has a line of its own, so that none takes another out of what is drawn.
        let now = |value: &String| tr!("{setting} now: {value}", setting = setting, value = value);
        let in_file = |value: &String| {
            tr!(
                "{setting} in the file: {value}",
                setting = setting,
                value = value
            )
        };
        let saved = saved.iter().map(now);
        let lines = saved.chain(file.iter().map(in_file));
        return lines.map(Line::from).collect();
    }
    vec![Line::from(tr!(
        "{setting}: {from} to {to}",
        setting = setting,
        from = value_words(difference, false),
        to = value_words(difference, true)
    ))]
}

/// The words of the box that confirms the change of `difference` on its own (SEC-065).
pub fn confirmation_words(difference: &Difference) -> String {
    match difference.member {
        Member::Emulators => tr!(
            "Use the emulator addresses from the file: {addresses}",
            addresses = value_words(difference, true)
        ),
        Member::Environment => tr!(
            "Change its environment from {from} to {to}",
            from = value_words(difference, false),
            to = value_words(difference, true)
        ),
        Member::ReadOnly if difference.file_as::<bool>() == Some(true) => tr!("Make it read-only"),
        Member::ReadOnly => tr!("Let it make changes: it is no longer read-only"),
        _ => tr!(
            "Apply this change to {setting}",
            setting = member_words(difference.member)
        ),
    }
}

/// The import dialog's title for the file `name`: it names what the file holds that the dialog
/// can bring in, settings, connections and saved queries (LOC-040). It follows the file, not the sections
/// ticked, so that it stays the same while the user works in the dialog.
pub fn title(review: &ImportOutput, name: &str) -> String {
    title_for(
        review.settings_in_file,
        !review.connections.is_empty(),
        review.queries.is_some(),
        name,
    )
}

/// The title for a file that holds settings, connections, saved queries, several of them, or
/// (said as settings, the dialog's first section) none.
fn title_for(settings: bool, connections: bool, queries: bool, name: &str) -> String {
    match (settings, connections, queries) {
        (true, true, true) => tr!(
            "Import settings, connections and saved queries from {name}?",
            name = name
        ),
        (true, false, true) => tr!(
            "Import settings and saved queries from {name}?",
            name = name
        ),
        (false, true, true) => tr!(
            "Import connections and saved queries from {name}?",
            name = name
        ),
        (false, false, true) => tr!("Import saved queries from {name}?", name = name),
        (true, true, false) => tr!("Import settings and connections from {name}?", name = name),
        (false, true, false) => tr!("Import connections from {name}?", name = name),
        (_, false, false) => tr!("Import settings from {name}?", name = name),
    }
}

/// What an applied import did to the connections, in words; `None` when it touched none.
pub fn outcome(output: &ImportOutput) -> Option<String> {
    let touched = output
        .added
        .saturating_add(output.copied)
        .saturating_add(output.replaced);
    if touched == 0 && output.left_out == 0 {
        return None;
    }
    let mut parts = vec![tr!(
        one: "{count} connection added",
        other: "{count} connections added",
        count = output.added,
    )];
    parts.push(tr!(
        one: "{count} added as a copy",
        other: "{count} added as copies",
        count = output.copied,
    ));
    parts.push(tr!(
        one: "{count} replaced",
        other: "{count} replaced",
        count = output.replaced,
    ));
    parts.push(tr!(
        one: "{count} left out",
        other: "{count} left out",
        count = output.left_out,
    ));
    let mut sentence = tr!("Connections: {list}.", list = parts.join(", "));
    if output.added.saturating_add(output.copied) > 0 {
        sentence.push(' ');
        sentence.push_str(&tr!(
            "Connections added from a file need their credentials before they can be used: Home \
             says what each one needs."
        ));
    }
    Some(sentence)
}

#[cfg(test)]
mod tests {
    use firecraft_engine::commands::settings::ConnectionImport;
    use firecraft_engine::connections::texts::kept;
    use firecraft_engine::connections::view::{MethodName, Shown, Tag};

    use firecraft_engine::connections::transfer::{Difference, Member};
    use serde_json::{Value, json};

    use super::{Picks, confirmation_words, copy_name, difference_lines, title_for};

    fn difference(member: Member, saved: Value, file: Value) -> Difference {
        Difference {
            member,
            saved,
            file,
            confirm: None,
        }
    }

    /// The words of the lines that say `change`.
    fn said(change: &Difference) -> Vec<String> {
        let lines = difference_lines("one", "Shop", change).into_iter();
        lines.map(|line| line.words).collect()
    }

    /// Resources as they are compared: without the mark that says how each came into the set.
    fn buckets(numbers: std::ops::Range<usize>) -> Value {
        let named = |number| json!({ "kind": "bucket", "name": format!("demo-bucket-{number}") });
        Value::Array(numbers.map(named).collect())
    }

    /// A change of a list of resources says what is added and what is taken away, by name, with
    /// how many more there are, and never "none" for a list that holds something (SEC-065).
    #[test]
    fn a_change_of_resources_names_what_is_added_and_what_is_taken_away() {
        firecraft_testkit::covers!("SEC-065", "SEC-128");
        for (member, setting) in [
            (Member::ResourceSet, "Resource set"),
            (Member::AddedResources, "Resources added by hand"),
            (Member::ReadOnlyResources, "Read-only resources"),
        ] {
            let lines = |saved, file| said(&difference(member, saved, file));
            let many = lines(Value::Null, buckets(0..41));
            assert_eq!(many.len(), 1, "{many:?}");
            assert!(many[0].starts_with(&format!(
                "{setting}, added: bucket demo-bucket-0, bucket demo-bucket-1, "
            )));
            assert!(many[0].ends_with(" more"), "{many:?}");
            assert!(many[0].chars().count() < 700, "{many:?}");
            // What weakens the protection stands first.
            let mut changes = [
                format!("{setting}, added: bucket demo-bucket-3"),
                format!("{setting}, taken away: bucket demo-bucket-0"),
            ];
            if member == Member::ReadOnlyResources {
                changes.reverse();
            }
            assert_eq!(lines(buckets(0..3), buckets(1..4)), changes);
            // Another order alone is said with the names as well.
            assert_eq!(
                lines(buckets(0..2), json!([buckets(1..2)[0], buckets(0..1)[0]])),
                [format!(
                    "{setting}: bucket demo-bucket-0, bucket demo-bucket-1 to bucket \
                     demo-bucket-1, bucket demo-bucket-0"
                )]
            );
        }
    }

    /// A mark that moves from a resource to one of another kind with the same name is said with
    /// both kinds (SEC-065).
    #[test]
    fn a_mark_that_moves_to_a_namesake_of_another_kind_is_told_apart() {
        firecraft_testkit::covers!("SEC-065", "SEC-128");
        let one = |kind: &str| json!([{ "kind": kind, "name": "prod" }]);
        let moves =
            |from: &str, to: &str| said(&difference(Member::ReadOnlyResources, one(from), one(to)));
        assert_eq!(
            moves("firestoreDatabase", "bucket"),
            [
                "Read-only resources, taken away: Firestore database prod",
                "Read-only resources, added: bucket prod",
            ]
        );
        assert_eq!(
            moves("bucket", "databaseInstance"),
            [
                "Read-only resources, taken away: bucket prod",
                "Read-only resources, added: Realtime Database prod",
            ]
        );
    }

    /// Every name that a line has no room for can be shown, a hundred at a time, whatever the order
    /// of the file; a line that names all of them has no list (SEC-065).
    #[test]
    fn every_name_that_a_line_leaves_out_can_be_shown() {
        firecraft_testkit::covers!("SEC-065", "SEC-128");
        let change = difference(
            Member::ReadOnlyResources,
            buckets(0..230),
            buckets(200..271),
        );
        let lines = difference_lines("one", "Shop", &change);
        let names: Vec<_> = lines
            .iter()
            .map(|line| line.names.as_ref().unwrap())
            .collect();
        let [removed, added] = names[..] else {
            panic!("two lists");
        };
        let mut picks = Picks::default();
        assert_eq!(picks.listed(removed), 0);
        assert_eq!(picks.list_words(added), "Show all 41 that are added");
        for (words, listed) in [
            ("Show 100 of 200 that are taken away", 100),
            ("Show all 200 that are taken away", 200),
            ("Hide the names of what is taken away", 0),
        ] {
            assert_eq!(picks.list_words(removed), words);
            picks.list_more(&removed.key, removed.count());
            assert_eq!(picks.listed(removed), listed);
            assert_eq!(picks.listed(added), 0, "the other list has its own state");
        }
        let all: Vec<_> = removed.first(removed.count()).collect();
        assert_eq!(all.len(), 200);
        assert_eq!(all[199], "bucket demo-bucket-199");

        assert_eq!(
            picks.list_name(added),
            "Show all 41 that are added: Read-only resources, Shop"
        );

        // Two lists do not open together: neither of two connections nor of two settings.
        let many = |member| difference(member, Value::Null, buckets(0..1_000));
        let [set, by_hand] = [Member::ResourceSet, Member::AddedResources].map(many);
        let lines = [
            difference_lines("one", "Shop", &set),
            difference_lines("two", "Shop", &set),
            difference_lines("one", "Shop", &by_hand),
        ];
        let [one, two, other] = lines.each_ref().map(|it| it[0].names.as_ref().unwrap());
        picks.list_more(&one.key, one.count());
        assert_eq!(
            [one, two, other].map(|names| picks.listed(names)),
            [100, 0, 0]
        );
        // The line counts every name that it leaves out, however many there are.
        let words = &lines[0][0].words;
        let named = words.matches("bucket demo-bucket-").count();
        assert!(
            words.ends_with(&format!(" and {} more", 1_000_usize.saturating_sub(named))),
            "{words}"
        );

        let few = difference(Member::ResourceSet, Value::Null, buckets(0..3));
        assert!(difference_lines("one", "Shop", &few)[0].names.is_none());
        // One name that is cut is whole in its list.
        let long = "n".repeat(253);
        let cut = json!([{ "kind": "bucket", "name": long }]);
        let cut = difference(Member::ResourceSet, Value::Null, cut);
        let lines = difference_lines("one", "Shop", &cut);
        let names = lines[0].names.as_ref().unwrap();
        assert_eq!(names.first(1).next().unwrap(), format!("bucket {long}"));
    }

    /// Every address that a replace brings is read whole, however long the others are, and the
    /// question about them keeps its words (SEC-065, SEC-128).
    #[test]
    fn a_change_of_emulators_shows_every_address_whole() {
        firecraft_testkit::covers!("SEC-065", "SEC-128");
        let services = [
            "firestore",
            "authentication",
            "realtimeDatabase",
            "cloudStorage",
        ];
        let host = |end: &str| format!("http://{}{end}.example.com:8080", "a.".repeat(110));
        let all = |end: &str| {
            let one = |service: &&str| json!({ "service": service, "address": host(end) });
            Value::Array(services.iter().map(one).collect())
        };
        let change = difference(Member::Emulators, all("saved"), all("file"));
        let lines = said(&change);
        assert_eq!(lines.len(), 8, "{lines:?}");
        for (line, end) in lines
            .iter()
            .zip(["saved"; 4].into_iter().chain(["file"; 4]))
        {
            assert!(line.ends_with(&host(end)), "{line}");
            assert!(line.chars().count() < 1_000, "{line}");
        }
        let question = confirmation_words(&change);
        assert!(question.ends_with(" and 3 more"), "{question}");
        assert!(question.chars().count() < 1_000, "{question}");

        let short = |port| json!([{ "service": "firestore", "address": format!("http://127.0.0.1:{port}") }]);
        assert_eq!(
            said(&difference(Member::Emulators, short(8080), short(8081))),
            [
                "Emulator addresses: Firestore at http://127.0.0.1:8080 to Firestore at \
              http://127.0.0.1:8081"
            ]
        );
    }

    /// The name of a copy is one that the engine keeps as it is, however long the file's name is,
    /// and says that it is a copy (SEC-128, LOC-045).
    #[test]
    fn the_name_of_a_copy_is_one_that_a_connection_may_have() {
        firecraft_testkit::covers!("SEC-128", "LOC-045");
        let copy_of = |name: &str| {
            copy_name(&ConnectionImport {
                id: String::new(),
                name: Shown::of(name),
                project_id: String::new(),
                method: MethodName::Gcloud,
                environment: Tag::Staging,
                saved_name: None,
                offered: Vec::new(),
                names_not_used: None,
                chosen: None,
                differences: Vec::new(),
                drops_credential: None,
                weakening: Vec::new(),
                unusable: None,
                emulators: Vec::new(),
            })
        };
        assert_eq!(copy_of("Shop"), "Shop (copy)");
        assert_eq!(copy_of("a\nb"), "a□b (copy)");
        assert_eq!(copy_of("Shop "), "Shop (copy)");
        for length in [193, 194, 199, 200, 201, 900] {
            let name = copy_of(&"n".repeat(length));
            assert_eq!(kept(&name), name, "{length}");
            assert_eq!(name.chars().count(), 200, "{length}");
            assert!(name.ends_with(" (copy)"), "{length}: {name}");
            assert_eq!(name.contains('…'), length > 193, "{length}: {name}");
        }
    }

    #[test]
    fn the_title_names_what_the_file_holds() {
        firecraft_testkit::covers!("LOC-045");
        // The title names the sections of LOC-045 that the file holds; the dialog itself is
        // proved for LOC-040 by the interface tests of Settings, Data.
        assert_eq!(
            title_for(true, false, false, "laptop.json"),
            "Import settings from laptop.json?"
        );
        assert_eq!(
            title_for(false, true, false, "laptop.json"),
            "Import connections from laptop.json?"
        );
        assert_eq!(
            title_for(true, true, false, "laptop.json"),
            "Import settings and connections from laptop.json?"
        );
        assert_eq!(
            title_for(false, false, true, "laptop.json"),
            "Import saved queries from laptop.json?"
        );
        assert_eq!(
            title_for(true, true, true, "laptop.json"),
            "Import settings, connections and saved queries from laptop.json?"
        );
    }
}
