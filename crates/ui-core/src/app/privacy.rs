//! The privacy statement in the app (SEC-093): everything that leaves the device, to which host,
//! and when, as `PRIVACY.md` at the root of the repository says it, in the interface's own
//! translatable text. Settings, Privacy and first run (`super::first_run`) show it in short,
//! with the whole of it a press away.
//!
//! Nothing is fetched and nothing is a web view: the statement is part of the build, so that what
//! the app says is what the build does. A test holds it to the egress policy, as the repository's
//! statement is held: every host the policy can admit is named here and no other host is. Each row
//! also lists the kinds of request it speaks of ([`HostRow::requests`]), which tests hold to the
//! requests the code can send and to those a session really sends.
//!
//! The statement is the same on desktop and on the web. Its last part, what the host of the web
//! app records, is shown on desktop too: SEC-093 asks the app to say it without naming a
//! platform, and a desktop user may open the web app as well.

use firecraft_i18n::tr;

/// One part of the statement, in the order it is read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    Heading(String),
    Paragraph(String),
    /// An item of a list.
    Item(String),
    /// A row of the table of hosts.
    Host(HostRow),
}

/// A row of the table of what FireCraft sends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostRow {
    pub hosts: String,
    pub sent: String,
    pub when: String,
    /// The requests that the words above speak of.
    pub requests: Vec<RequestKind>,
}

fn host(hosts: String, sent: String, when: String, requests: Vec<RequestKind>) -> Block {
    Block::Host(HostRow {
        hosts,
        sent,
        when,
        requests,
    })
}

/// A kind of request that a row of the table speaks of. Tests hold the kinds to the requests the
/// code can send and to those a session really sends, so that a new one fails until the statement
/// says what it sends.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RequestKind {
    /// Asking for an access token: with an assertion, a code or a renewal.
    Token,
    Revocation,
    TokenInformation,
    /// Listing the projects an account reaches.
    Projects,
    /// One project's number.
    Project,
    /// Listing the Firestore databases of a project.
    Databases,
    /// The connection test's request to Authentication.
    Accounts,
    /// The connection test's request to the Realtime Database.
    Instances,
    /// The connection test's request to Cloud Storage.
    Buckets,
    CollectionIds,
    /// Listing the documents of a collection.
    Documents,
    /// Reading named documents.
    DocumentsByName,
    Query,
    /// Counts and sums over a query.
    Aggregation,
    /// Creating, editing and deleting documents.
    Changes,
    /// Finding and testing an emulator, with nothing of the user's.
    EmulatorProbe,
}

/// What reading and changing documents sends.
const DOCUMENTS: [RequestKind; 6] = [
    RequestKind::CollectionIds,
    RequestKind::Documents,
    RequestKind::DocumentsByName,
    RequestKind::Query,
    RequestKind::Aggregation,
    RequestKind::Changes,
];

/// The whole statement, as `PRIVACY.md` says it.
pub fn statement() -> Vec<Block> {
    use Block::{Heading, Item, Paragraph};
    vec![
        Paragraph(tr!(
            "FireCraft runs on your device. It has no server of its own, no account, no \
             telemetry, no analytics and no crash reporting. This statement lists everything \
             that leaves your device: what, to which host, and when."
        )),
        Paragraph(tr!(
            "The list of hosts is enforced, not promised. Every request FireCraft itself makes \
             passes one check that refuses any host not named in the table below before a name \
             is looked up or a connection is opened, and a test fails when the table names a \
             host that check would refuse, or leaves out one it can admit."
        )),
        Heading(sends_heading()),
        Paragraph(tr!(
            "Requests to Google go straight from your device to Google over HTTPS. Requests to \
             the Firebase emulators go to this machine, or to an emulator host you added, as the \
             last two rows say. Nothing passes through a server of FireCraft's."
        )),
        host(
            tr!("oauth2.googleapis.com"),
            tr!(
                "With a service account key: a request for an access token, signed with the \
                 key, that names the service account and the access asked for. The key itself \
                 never leaves your device."
            ),
            tr!(
                "When you add or test a connection, and when a connection you use needs a new \
                 token."
            ),
            vec![RequestKind::Token],
        ),
        host(
            tr!("oauth2.googleapis.com"),
            tr!(
                "With a Google sign-in: the exchange of the code your browser brought back and \
                 later renewals of the access token, each naming the OAuth client you created, \
                 with its secret; and, when you sign out, the revocation of the account's token, \
                 which carries only that token."
            ),
            tr!(
                "When you sign in, when FireCraft lists that account's projects or you use a \
                 connection of it, and when you sign out."
            ),
            vec![RequestKind::Token, RequestKind::Revocation],
        ),
        host(
            tr!("oauth2.googleapis.com"),
            tr!(
                "With a gcloud connection only: one token-information call for each token that \
                 your gcloud printed, to learn when it expires and which account it belongs to. \
                 To recognise your gcloud and to get each token, FireCraft runs it, and gcloud \
                 talks to Google by itself, as it does when you run it; those requests are \
                 gcloud's, not FireCraft's."
            ),
            tr!("When you choose your gcloud, and when that connection needs a token."),
            vec![RequestKind::TokenInformation],
        ),
        host(
            tr!("firebase.googleapis.com"),
            tr!(
                "Your access token and a request for the list of projects it can reach, or for \
                 one project's number."
            ),
            tr!(
                "Right after you sign in with a Google account, when you list the projects of a \
                 Google or gcloud account or refresh those of a connection, and in the \
                 connection test."
            ),
            vec![RequestKind::Projects, RequestKind::Project],
        ),
        host(
            tr!("firestore.googleapis.com"),
            tr!(
                "Your access token and what you ask to read or change: the project and the \
                 database, the paths of collections and documents, your queries with the values \
                 in them, and, for a change you make or undo, the documents and fields it writes \
                 or deletes. Google answers with the names of databases and collections and with \
                 the documents, which FireCraft shows; it keeps one only to undo a change, as \
                 Undo snapshots below says. The connection test asks only for the list of \
                 databases, and that answer is not shown and not kept."
            ),
            tr!(
                "When you open a database, a collection or a document, read more of one, read it \
                 again, or run a query or count its results; when you create, edit, copy or \
                 delete documents or undo that, which also reads the documents concerned; and in \
                 the connection test, which runs when you add a connection and when you ask for it."
            ),
            [&[RequestKind::Databases], &DOCUMENTS[..]].concat(),
        ),
        host(
            tr!(
                "identitytoolkit.googleapis.com, firebasedatabase.googleapis.com, \
                 firebasestorage.googleapis.com"
            ),
            tr!(
                "Your access token and one small read-only request per service. The answers, one \
                 of which can hold a user account of your project, are used only to say whether \
                 the service can be reached; they are not shown and not kept."
            ),
            tr!(
                "In the connection test, which runs when you add a connection and when you ask \
                 for it."
            ),
            vec![
                RequestKind::Accounts,
                RequestKind::Instances,
                RequestKind::Buckets,
            ],
        ),
        host(
            tr!("storage.googleapis.com, *.firebaseio.com, *.firebasedatabase.app"),
            tr!(
                "Nothing in this version. These hosts are admitted for the Cloud Storage and \
                 Realtime Database screens, which later versions add."
            ),
            tr!("Never in this version."),
            Vec::new(),
        ),
        host(
            tr!("This machine (127.0.0.1, ::1, localhost)"),
            tr!(
                "Requests to find and test running Firebase emulators, which carry nothing of \
                 yours; and, when you browse an emulator connection, the same paths, queries \
                 and changes as to Firestore above, answered with the emulator's documents. All of an \
                 emulator connection's requests carry the emulators' own fixed admin token and \
                 never a credential of yours."
            ),
            tr!(
                "In the desktop app on Windows and macOS once at start, to find running emulators, \
                 unless you turn Find emulators at start off; when you open the emulators \
                 method of Add connection, or ask to find emulators; and when you add, test \
                 or use an emulator connection."
            ),
            [&[RequestKind::EmulatorProbe], &DOCUMENTS[..]].concat(),
        ),
        host(
            tr!("An emulator host you added (desktop app only)"),
            tr!(
                "The same requests as to an emulator on this machine, over plain HTTP unless you \
                 gave an https address. The app marks such a connection as not encrypted."
            ),
            tr!("Only after you add that host yourself."),
            [&[RequestKind::EmulatorProbe], &DOCUMENTS[..]].concat(),
        ),
        Paragraph(tr!(
            "Every request of the desktop app names the app as FireCraft/<version>; in the web \
             app your browser names itself instead. No request carries an identifier of your \
             device or of your installation. A connection's requests to the Firebase and Cloud \
             services, made with a user's credential (a Google sign-in, a pasted token, or \
             a gcloud sign-in of a person's account), also name a quota project in the \
             x-goog-user-project header: the Google Cloud project that Google counts the request \
             against, which is the connection's own project unless you choose another or, for a \
             Google sign-in, choose to send none. The listing of an account's projects and the \
             token requests name none."
        )),
        Paragraph(tr!(
            "A token you paste is sent only to the Google services above with your requests, \
             and never anywhere else to inspect it."
        )),
        Paragraph(tr!(
            "This version does not check for new releases. When that arrives it will be off \
             until you turn it on, and it will be one request to api.github.com that carries \
             nothing about you."
        )),
        Heading(browser_heading()),
        Paragraph(tr!(
            "FireCraft never shows a sign-in page itself. To sign in with a Google account it \
             opens Google's page (accounts.google.com) in your own browser. FireCraft sees \
             neither your password nor that page. The address it opens names the OAuth client \
             you created, the access asked for, an address on this machine (127.0.0.1) where \
             your browser returns with a one-time code, and two random values made for that one \
             sign-in. When you sign an account in again, or grant it more access, the address \
             also names that account's Google identifier, so that Google offers the right \
             account."
        )),
        Paragraph(tr!(
            "Links in the app, such as the Google Cloud console page where an API is turned on \
             (console.cloud.google.com, console.developers.google.com) or the page of your \
             Google Account where access is removed (myaccount.google.com), also open in your \
             browser, and only when you choose them. FireCraft itself never requests these \
             hosts."
        )),
        Heading(tr!("What your system may send by itself")),
        Item(tr!(
            "To check a certificate, your operating system may contact the certificate's \
             issuer, for instance to ask whether it was revoked. That request is the system's \
             own and carries nothing from FireCraft."
        )),
        Item(tr!(
            "Your system looks up the names of the hosts above with whatever DNS service it is \
             set to use, and your network can see those names, as it can for any app."
        )),
        Item(tr!(
            "The desktop app uses no proxy in this version, even one that your system or \
             environment names."
        )),
        Item(tr!(
            "In the web app your browser makes these choices. To each request the web app \
             sends, your browser adds its own user agent and the address of the site, and it \
             asks the host's permission first, as browsers do for every site. The web app sends \
             no cookie and no referrer with a request."
        )),
        Heading(tr!("What stays on your device")),
        Paragraph(tr!(
            "In the desktop app your credentials (service account keys, Google sign-ins and OAuth \
             clients) and everything listed below are kept on your device in a store that is \
             encrypted. The key that protects it is held by your operating-system account \
             (Windows Credential Manager, the macOS keychain). On Linux this version keeps none \
             of it, because it has no key store there yet, and so it can add no connection and \
             sends no request."
        )),
        Paragraph(tr!(
            "FireCraft saves a document it reads only when you change it, so that you can undo \
             the change. A query or a filter is saved with the values you gave it, and a path with the document IDs in it. This is what it saves \
             besides credentials; Data in Settings lists each kind with how long it is kept, and \
             clears it:"
        )),
        Item(tr!("Settings: what you choose in Settings.")),
        Item(tr!(
            "Connections: the project of each, its name, group, colour and notes, how it signs in \
             and as whom, what you set for it, and when it was added and last used."
        )),
        Item(tr!(
            "Open tabs and panes: the connection, database and path that each one shows, and how; \
             in panels, also the path you chose: document IDs, and names of collections and fields."
        )),
        Item(tr!(
            "Saved queries: the queries you save, with their names."
        )),
        Item(tr!(
            "Query history: the queries you ran, with the values you gave them, on which database \
             and when, and never what they returned."
        )),
        Item(tr!(
            "Known names: the databases and the paths of collections that FireCraft has seen, and \
             when it last saw them."
        )),
        Item(tr!(
            "Usage history: for each day, connection, database and path, how many documents were \
             read, written and deleted, and how many bytes."
        )),
        Item(tr!(
            "Saved views and filters: how you set a collection to be shown, in panels with the \
             path you chose, and your filters."
        )),
        Item(tr!(
            "Activity log: the changes you make to your data: when, on which project and database \
             and as whom, which documents, how each ended, and the values you wrote unless you \
             turn undo off."
        )),
        Item(tr!(
            "Undo snapshots: each document as it was before you changed it, unless you turn undo \
             off."
        )),
        Item(tr!(
            "Copy kept before an update: all of the above as it was before a new version changed \
             its form, credentials included."
        )),
        Paragraph(tr!(
            "The desktop app's logs are plain text files in a folder of their own \
             (%LOCALAPPDATA%\\FireCraft\\logs on Windows, ~/Library/Logs/FireCraft on macOS, \
             ~/.local/state/firecraft/logs on Linux, or under $XDG_STATE_HOME when that is set). \
             They are not encrypted, which is why they hold nothing of yours: a line about a \
             request records its method, host, path template, status, duration and sizes, every \
             other line holds only fixed words and numbers, and no line holds a token, a key, \
             an identifier of yours or data read from a project. A crash leaves a note in the \
             same logs and sends nothing."
        )),
        Paragraph(tr!(
            "The web app keeps the same kinds of data, but for credentials, in your browser's \
             storage for its site (IndexedDB), encrypted with keys that the browser holds and \
             that the page's script cannot read out. If you set a passphrase under Data in \
             Settings, all of it can be opened only with that passphrase. The web app never \
             saves a token. It can save a service account key only under such a passphrase, \
             encrypted under it, and no screen of this version offers to. What is not saved \
             stays in the page's memory and is gone when you close or reload the tab, and the \
             app then asks for the credential again. It offers no Google sign-in, runs no \
             gcloud and writes no log file in this version."
        )),
        Paragraph(tr!(
            "When you first save something in the web app, it asks your browser to keep that \
             data, and Data in Settings shows the answer. Without it, the browser may clear the \
             data when it runs short of space. Safari, whether or not it agreed, deletes a \
             site's data after seven days of use in which you did not open the site. In a \
             browser that offers no secure connection, IndexedDB, WebCrypto or Web Locks to the \
             page, the web app saves nothing, says what is missing, and can add no connection."
        )),
        Paragraph(tr!(
            "Erase all data, under Data in Settings, removes the store, its key, the copy of the \
             store kept before an upgrade, and the logs with any crash notes; in the web app it \
             removes the site's database with its keys and lets go of the credentials held in \
             the page. It does not revoke a Google sign-in at Google; the confirmation names \
             the page of your Google Account where you do that. On Linux, where nothing is kept \
             to erase yet, remove the logs by deleting their folder. The app also makes a store \
             folder there that holds nothing of yours, ~/.local/share/firecraft/store (or under \
             $XDG_DATA_HOME when that is set), which you may delete as well."
        )),
        Heading(tr!("The hosted web app")),
        Paragraph(tr!(
            "The web app is a set of static files. Once it has loaded, the page can reach only \
             its own origin, the hosts in the table above and this machine: its content \
             security policy admits no other. The page sets no cookie and loads no script, font \
             or image from another site."
        )),
        Paragraph(tr!(
            "Whoever serves those files sees what every web host sees. No reference deployment \
             is published yet. When one is, it will be served by Firebase Hosting, which uses \
             the IP addresses of incoming requests to detect abuse and to analyse usage, and \
             keeps them for a few months."
        )),
        Paragraph(tr!(
            "Hosting can also keep a log of each request: the address requested, the status, \
             the sizes, the referrer, the browser's user agent, the IP address and the country \
             and city derived from it, for 30 days by default. That log is the only way use of \
             the hosted app may be counted, and it needs no code in the page. It is off unless \
             this statement says otherwise; before it is turned on, this statement will say so, \
             with how long entries are kept and who can read them."
        )),
        Paragraph(tr!(
            "If you would rather not rely on any host, use the desktop app, or serve the files \
             of a release yourself."
        )),
        Heading(tr!("Changes")),
        Paragraph(tr!(
            "This statement changes with the app. Each release's notes say when a host, a \
             request or a stored item was added."
        )),
    ]
}

/// The heading of the section whose table lists every host FireCraft requests.
fn sends_heading() -> String {
    tr!("What FireCraft sends")
}

/// The heading of the section that names what is only opened in the browser.
fn browser_heading() -> String {
    tr!("What FireCraft opens in your browser")
}

/// The texts of one section of the whole statement: from its heading to the next.
fn section_texts(heading: &str) -> Vec<String> {
    let mut inside = false;
    let mut texts = Vec::new();
    for block in statement() {
        match block {
            Block::Heading(text) => inside = text == heading,
            Block::Paragraph(text) | Block::Item(text) if inside => texts.push(text),
            Block::Host(row) if inside => texts.extend([row.hosts, row.sent, row.when]),
            Block::Paragraph(_) | Block::Item(_) | Block::Host(_) => {}
        }
    }
    texts
}

/// The texts of the section that lists what FireCraft sends, to which host and when: the hosts
/// it names are those FireCraft requests.
#[must_use]
pub fn sent_texts() -> Vec<String> {
    section_texts(&sends_heading())
}

/// The texts of the section that names what FireCraft opens in the browser: the hosts it names
/// are only opened there, never requested.
#[must_use]
pub fn browser_texts() -> Vec<String> {
    section_texts(&browser_heading())
}

/// The statement in short, for first run (UX-165): what FireCraft sends, what else happens
/// without it sending anything, and that it sends nothing else.
#[must_use]
pub fn short_statement() -> Vec<String> {
    vec![
        tr!(
            "FireCraft runs on your device. It has no server, account, telemetry or analytics of \
             its own."
        ),
        tr!(
            "It sends requests only to Google, for the projects you connect and the accounts \
             you sign in with, and to Firebase emulators on this machine or on a host you \
             added, straight from your device. Reading Firestore sends the paths you open and \
             your queries, and brings the documents back; changing it sends what you change."
        ),
        tr!(
            "On Windows and macOS the desktop app also looks for emulators on this machine when \
             it starts, unless you turn that off, and the web app is loaded from the site \
             that serves it, which sees your address as every web host does."
        ),
        tr!(
            "FireCraft sends nothing else. What it saves stays on your device, encrypted: your \
             connections, settings and queries, the names it has seen, daily counts of what it \
             read, the changes you make with what was there before, so that you can undo them, and in \
             the desktop app your credentials. It saves no other document it reads."
        ),
    ]
}

/// The one sentence about the release check, which this version does not have (SEC-025): there
/// is no control to show, only that nothing is looked for.
#[must_use]
pub fn release_check_sentence() -> String {
    tr!("FireCraft does not look for new versions by itself.")
}

/// Every text of the whole statement, in the order it is shown: headings, paragraphs, items,
/// and for each row of the table its hosts, what is sent and when. A test reads the hosts the
/// app names from it.
#[must_use]
pub fn statement_texts() -> Vec<String> {
    statement()
        .into_iter()
        .flat_map(|block| match block {
            Block::Heading(text) | Block::Paragraph(text) | Block::Item(text) => vec![text],
            Block::Host(row) => vec![row.hosts, row.sent, row.when],
        })
        .collect()
}
