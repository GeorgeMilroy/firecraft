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
    Difference, FileEmulator, FileMethod, FileQuotaProject, FileService, FileTag, Member,
    ResourceNamed,
};
use firecraft_engine::connections::view::{MethodName, Shown, Tag};
use firecraft_i18n::tr;
use firecraft_model::outside::SHOWN_CHARACTERS;

use super::connections::some_of;
use crate::status::Environment;
use crate::tokens::data::LISTED_CHARACTERS;
use crate::wire;

/// What the user chose for the connections of a file, kept while the dialog is open.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Picks {
    /// The choice for each connection, by ID; none until the user makes one.
    choices: BTreeMap<String, Choice>,
    /// The confirmation keys of the changes the user ticked.
    confirmed: BTreeSet<String>,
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

/// The names of `resources`, each cleaned and cut (SEC-128), as many as a line has room for and how
/// many more there are; `None` when there is none.
fn names(resources: &[ResourceNamed]) -> Option<String> {
    let names = resources.iter().map(|it| Shown::of(it.name).shown);
    let names: Vec<String> = names.collect();
    (!names.is_empty()).then(|| some_of(&names))
}

/// What of a saved connection `difference` changes, in lines. Of a list of resources that is what
/// is added to it and what is taken away: those that stay would hide it.
pub fn difference_lines(difference: &Difference) -> Vec<String> {
    let setting = member_words(difference.member);
    let [saved, file] = [false, true].map(|file| difference.resources(file));
    // A file may name any number of them.
    let but = |these: &[ResourceNamed], those: &[ResourceNamed]| {
        let those: BTreeSet<_> = those.iter().collect();
        let others = these.iter().filter(|it| !those.contains(it));
        names(&others.copied().collect::<Vec<_>>())
    };
    let added = but(&file, &saved).map(|names| {
        tr!(
            "{setting}, added: {names}",
            setting = setting,
            names = names
        )
    });
    let removed = but(&saved, &file).map(|names| {
        tr!(
            "{setting}, taken away: {names}",
            setting = setting,
            names = names
        )
    });
    let changed: Vec<String> = added.into_iter().chain(removed).collect();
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
        return saved.chain(file.iter().map(in_file)).collect();
    }
    vec![tr!(
        "{setting}: {from} to {to}",
        setting = setting,
        from = value_words(difference, false),
        to = value_words(difference, true)
    )]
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

    use super::{confirmation_words, copy_name, difference_lines, title_for};

    fn difference(member: Member, saved: Value, file: Value) -> Difference {
        Difference {
            member,
            saved,
            file,
            confirm: None,
        }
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
            let lines = |saved, file| difference_lines(&difference(member, saved, file));
            let many = lines(Value::Null, buckets(0..41));
            assert_eq!(many.len(), 1, "{many:?}");
            assert!(
                many[0].starts_with(&format!("{setting}, added: demo-bucket-0, demo-bucket-1, "))
            );
            assert!(many[0].ends_with(" more"), "{many:?}");
            assert!(many[0].chars().count() < 700, "{many:?}");
            assert_eq!(
                lines(buckets(0..3), buckets(1..4)),
                [
                    format!("{setting}, added: demo-bucket-3"),
                    format!("{setting}, taken away: demo-bucket-0"),
                ]
            );
            // Another order alone is said with the names as well.
            assert_eq!(
                lines(buckets(0..2), json!([buckets(1..2)[0], buckets(0..1)[0]])),
                [format!(
                    "{setting}: demo-bucket-0, demo-bucket-1 to demo-bucket-1, demo-bucket-0"
                )]
            );
        }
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
        let lines = difference_lines(&change);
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
            difference_lines(&difference(Member::Emulators, short(8080), short(8081))),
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
