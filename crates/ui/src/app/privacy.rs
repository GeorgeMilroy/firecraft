//! The privacy statement in the app (SEC-093): everything that leaves the device, to which host,
//! and when, as `PRIVACY.md` at the root of the repository says it, in the interface's own
//! translatable text. Settings, Privacy and first run ([`super::first_run`]) show it in short,
//! with the whole of it a press away.
//!
//! Nothing is fetched and nothing is a web view: the statement is part of the build, so that what
//! the app says is what the build does. A test holds it to the egress policy, as the repository's
//! statement is held: every host the policy can admit is named here and no other host is.
//!
//! The statement is the same on desktop and on the web. Its last part, what the host of the web
//! app records, is shown on desktop too: SEC-093 asks the app to say it without naming a
//! platform, and a desktop user may open the web app as well.

use egui::accesskit::Role;
use egui::{CornerRadius, Frame, Margin, RichText, Stroke, Ui, UiBuilder};
use firecraft_i18n::tr;

use crate::components::feedback;
use crate::fonts::{self, Type};
use crate::ident;
use crate::tokens::color::{Palette, Token};
use crate::tokens::contrast::Ink;
use crate::tokens::{self, radius, space, stroke};

/// The colors of the statement, on the surface of a card (UX-064).
pub const INKS: &[Ink] = &[HEADING, BODY, HOST, KEY];
/// A heading of the statement.
const HEADING: Ink = Ink::text(Token::Text, &[Token::Surface]);
/// A paragraph, an item of a list, and what a host row says.
const BODY: Ink = Ink::text(Token::Text, &[Token::Surface]);
/// The hosts of a row of the table.
const HOST: Ink = Ink::text(Token::Text, &[Token::Surface]);
/// The names of a host row's columns: what is sent, and when.
const KEY: Ink = Ink::text(Token::TextSecondary, &[Token::Surface]);

/// One part of the statement, in the order it is read.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Block {
    Heading(String),
    Paragraph(String),
    /// An item of a list.
    Item(String),
    /// A row of the table of hosts.
    Host(HostRow),
}

/// A row of the table of what FireCraft sends.
#[derive(Clone, Debug, PartialEq, Eq)]
struct HostRow {
    hosts: String,
    sent: String,
    when: String,
}

fn host(hosts: String, sent: String, when: String) -> Block {
    Block::Host(HostRow { hosts, sent, when })
}

/// The whole statement, as `PRIVACY.md` says it.
fn statement() -> Vec<Block> {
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
        ),
        host(
            tr!("firebase.googleapis.com"),
            tr!(
                "Your access token and a request for the list of projects it can reach, or for \
                 one project's number."
            ),
            tr!(
                "Right after you sign in with a Google account, when you list an account's \
                 projects, and in the connection test."
            ),
        ),
        host(
            tr!("firestore.googleapis.com, identitytoolkit.googleapis.com, \
                 firebasedatabase.googleapis.com, firebasestorage.googleapis.com"),
            tr!(
                "Your access token and one small read-only request per service. The answers are \
                 used only to say whether the service can be reached; they are not shown and not \
                 kept."
            ),
            tr!(
                "In the connection test, which runs when you add a connection and when you ask \
                 for it."
            ),
        ),
        host(
            tr!("storage.googleapis.com, *.firebaseio.com, *.firebasedatabase.app"),
            tr!(
                "Nothing in this version. These hosts are admitted for the Cloud Storage and \
                 Realtime Database screens, which later versions add."
            ),
            tr!("Never in this version."),
        ),
        host(
            tr!("This machine (127.0.0.1, ::1, localhost)"),
            tr!(
                "Requests to find running Firebase emulators, which carry nothing of yours; and \
                 the requests of an emulator connection, which carry the emulators' own fixed \
                 admin token and never a credential of yours."
            ),
            tr!(
                "In the desktop app on Windows and macOS once at start, to find running emulators, \
                 unless you turn Find emulators at start off; when you open the emulators \
                 method of Add connection, or ask to find emulators; and when you add, test \
                 or use an emulator connection."
            ),
        ),
        host(
            tr!("An emulator host you added (desktop app only)"),
            tr!(
                "The same requests as to an emulator on this machine, over plain HTTP unless you \
                 gave an https address. The app marks such a connection as not encrypted."
            ),
            tr!("Only after you add that host yourself."),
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
            "In the desktop app your credentials, connections and settings are kept on your \
             device in a store that is encrypted. The key that protects it is held by your \
             operating-system account (Windows Credential Manager, the macOS keychain). On \
             Linux this version keeps no credentials, connections or settings, because it has \
             no key store there yet, and so it can add no connection and sends no request."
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
            "The web app keeps your connections and settings in your browser's storage for its \
             site (IndexedDB), encrypted with keys that the browser holds and that the page's \
             script cannot read out. It never saves a service account key or a token: those \
             stay in the page's memory, are gone when you close or reload the tab, and the app \
             then asks for the credential again. It offers no Google sign-in, runs no gcloud \
             and writes no log file in this version."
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
             added, straight from your device."
        ),
        tr!(
            "On Windows and macOS the desktop app also looks for emulators on this machine when \
             it starts, unless you turn that off, and the web app is loaded from the site \
             that serves it, which sees your address as every web host does."
        ),
        tr!(
            "FireCraft sends nothing else. What it saves of your connections and settings, and \
             in the desktop app of your credentials, stays on your device, encrypted."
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

/// Draws the whole statement, laid out for reading at any width: headings, paragraphs, and the
/// table of hosts as one block a row, with what is sent and when under the hosts. Every text
/// can be selected and copied.
pub(crate) fn whole(ui: &mut Ui) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    for block in statement() {
        match block {
            Block::Heading(text) => {
                ui.add_space(space::M);
                ui.add(
                    egui::Label::new(
                        RichText::new(text)
                            .text_style(Type::Heading.style())
                            .color(HEADING.color(&palette)),
                    )
                    .wrap(),
                );
                ui.add_space(space::XS);
            }
            Block::Paragraph(text) => {
                text_block(ui, &text, &palette);
                ui.add_space(space::S);
            }
            Block::Item(text) => {
                ui.horizontal_top(|ui| {
                    ui.add(
                        egui::Label::new(Type::Body.wrapped(tr!("•")).color(BODY.color(&palette)))
                            .selectable(false),
                    );
                    text_block(ui, &text, &palette);
                });
                ui.add_space(space::XS);
            }
            Block::Host(row) => {
                host_row(ui, &row, &palette);
                ui.add_space(space::S);
            }
        }
    }
}

/// A selectable, wrapping text of the statement.
fn text_block(ui: &mut Ui, text: &str, palette: &Palette) {
    ui.add(
        egui::Label::new(Type::Body.wrapped(text).color(BODY.color(palette)))
            .selectable(true)
            .wrap(),
    );
}

/// One row of the table of hosts: a bordered group named by its hosts.
fn host_row(ui: &mut Ui, row: &HostRow, palette: &Palette) {
    let builder = UiBuilder::new()
        .accessibility_role(Role::Group)
        .accessibility_label(row.hosts.as_str());
    let _ = ui.scope_builder(builder, |ui| {
        Frame::new()
            .stroke(Stroke::new(stroke::HAIRLINE, palette.border))
            .corner_radius(CornerRadius::same(radius::CONTROL))
            .inner_margin(Margin::same(tokens::margin(space::M)))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(
                    egui::Label::new(
                        RichText::new(row.hosts.as_str())
                            .text_style(Type::Mono.style())
                            .color(HOST.color(palette)),
                    )
                    .selectable(true)
                    .wrap(),
                );
                ui.add_space(space::XS);
                for (key, value) in [(tr!("What is sent"), &row.sent), (tr!("When"), &row.when)] {
                    ui.add(
                        egui::Label::new(
                            Type::Small
                                .wrapped(key)
                                .family(fonts::bold())
                                .color(KEY.color(palette)),
                        )
                        .selectable(false),
                    );
                    text_block(ui, value, palette);
                    ui.add_space(space::XS);
                }
            });
    });
}

/// Settings, Privacy: the sentence that says no privacy setting exists yet, the statement in
/// short, and the whole statement under a disclosure. Closed at first, as About's list of
/// libraries is, so that the sections after it stay a short scroll away on a narrow window.
pub(crate) fn show(ui: &mut Ui, no_settings: &str) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    ui.add(egui::Label::new(Type::Body.wrapped(no_settings).color(KEY.color(&palette))).wrap());
    ui.add_space(space::S);
    for sentence in short_statement()
        .into_iter()
        .chain([release_check_sentence()])
    {
        text_block(ui, &sentence, &palette);
        ui.add_space(space::XS);
    }
    egui::CollapsingHeader::new(tr!("Read the whole privacy statement"))
        .id_salt(ident!("privacy-statement"))
        .icon(feedback::disclosure_icon)
        .show(ui, whole);
}
