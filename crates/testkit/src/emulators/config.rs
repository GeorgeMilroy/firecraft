//! The project ID, the ports and the files of one suite.

use std::collections::hash_map::RandomState;
use std::ffi::OsString;
use std::hash::{BuildHasher as _, Hasher as _};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::json;

use super::{HarnessError, Service};

/// The ports one suite listens on, all on `127.0.0.1`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ports {
    pub hub: u16,
    pub firestore: u16,
    /// The Firestore emulator's second port, a WebSocket for the Emulator UI. Not used by the
    /// harness, but it must not collide with another suite's.
    pub firestore_websocket: u16,
    pub auth: u16,
    pub database: u16,
    pub storage: u16,
    /// The logging emulator, which the CLI starts with the others although the Emulator UI that
    /// reads it is off (seen with 15.26.0). Unconfigured, it takes its default port 4500, and two
    /// suites starting at once then collide on it.
    pub logging: u16,
}

impl Ports {
    /// Seven ports that are free now. They are held open together, so that the operating system
    /// gives seven different ports, and released when this function returns: before the suite's
    /// files are written and before `firebase --version` runs, a second or more before the CLI
    /// binds them. Another process can take one in between; the CLI then exits before it is
    /// ready, and the harness starts again with new ports.
    #[cfg(test)]
    pub fn free() -> Result<Self, HarnessError> {
        Self::free_but(&[])
    }

    /// Seven free ports, none of them in `tried`: the ports of the attempts before, one of which
    /// another process had taken. The operating system may give a port again as soon as it is
    /// released, so a port of `tried` that it gives is held open, not used, until the seven are
    /// found.
    pub fn free_but(tried: &[u16]) -> Result<Self, HarnessError> {
        let mut held = Vec::new();
        let mut ports = Vec::new();
        // Each port given again is held, so at most `tried.len()` of them can be given.
        while ports.len() < 7 {
            let listener = crate::loopback_listener()
                .map_err(|error| HarnessError::io("cannot find a free port on 127.0.0.1", error))?;
            let port = listener
                .local_addr()
                .map(|address| address.port())
                .map_err(|error| HarnessError::io("cannot read a listening port", error))?;
            if !tried.contains(&port) {
                ports.push(port);
            }
            held.push(listener);
        }
        match ports.as_slice() {
            [
                hub,
                firestore,
                firestore_websocket,
                auth,
                database,
                storage,
                logging,
            ] => Ok(Self {
                hub: *hub,
                firestore: *firestore,
                firestore_websocket: *firestore_websocket,
                auth: *auth,
                database: *database,
                storage: *storage,
                logging: *logging,
            }),
            _ => Err(HarnessError::Setup(String::from(
                "the operating system did not give seven ports",
            ))),
        }
    }

    /// Every port of the set.
    pub const fn all(self) -> [u16; 7] {
        [
            self.hub,
            self.firestore,
            self.firestore_websocket,
            self.auth,
            self.database,
            self.storage,
            self.logging,
        ]
    }

    pub const fn of(self, service: Service) -> u16 {
        match service {
            Service::Firestore => self.firestore,
            Service::Auth => self.auth,
            Service::Database => self.database,
            Service::Storage => self.storage,
        }
    }
}

/// A project ID that no other run uses: `demo-` makes the CLI treat it as a demo project, which
/// needs no credential and reaches no Google service, and the random part keeps parallel runs
/// apart (QA-055). Project IDs have at most 30 characters; this one has 20.
pub fn project_id() -> String {
    let mut hasher = RandomState::new().build_hasher();
    hasher.write_u32(std::process::id());
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default();
    hasher.write_u128(nanos);
    let hash = hasher.finish();
    format!("demo-fc-{:012x}", hash & 0xffff_ffff_ffff)
}

/// Rules that refuse every client request. The harness and the tests use the emulators' admin
/// token (KC-020, KC-020a), which bypasses rules, so nothing the tests do depends on rules; but
/// the Storage emulator does not start without a rules file, and closed rules keep a forgotten
/// admin token from going unnoticed.
const FIRESTORE_RULES: &str = "rules_version = '2';
service cloud.firestore {
  match /databases/{database}/documents {
    match /{document=**} {
      allow read, write: if false;
    }
  }
}
";
/// Rules for the named database of [`Dirs::write_files`] that allow reads and refuse writes:
/// they differ from [`FIRESTORE_RULES`] and from the open rules the emulator falls back to, so
/// which rules it holds can be seen.
const NAMED_FIRESTORE_RULES: &str = "rules_version = '2';
// The named database's own rules (experiment E1).
service cloud.firestore {
  match /databases/{database}/documents {
    match /{document=**} {
      allow read: if true;
    }
  }
}
";
const NAMED_RULES_FILE: &str = "firestore-named.rules";
const DATABASE_RULES: &str = "{ \"rules\": { \".read\": false, \".write\": false } }\n";
const STORAGE_RULES: &str = "rules_version = '2';
service firebase.storage {
  match /b/{bucket}/o {
    match /{allPaths=**} {
      allow read, write: if false;
    }
  }
}
";

/// The directories of one suite, all inside one temporary directory that the harness creates
/// and removes.
#[derive(Clone, Debug)]
pub struct Dirs {
    /// The temporary directory itself; also the CLI's working directory, where it finds
    /// `firebase.json` and writes its debug logs. Only its owner may enter it on macOS and Linux,
    /// so other users of a shared machine cannot read the logs.
    pub root: PathBuf,
    /// The CLI's temporary directory (`TMPDIR`, `TEMP`, `TMP`): the hub locator file of KC-019 and
    /// the Storage emulator's blobs (and on Windows the JVMs' performance data) go here instead of
    /// the shared system directory, so that parallel runs do not share them and nothing is left
    /// behind. On macOS and Linux a JVM keeps its performance data in `/tmp/hsperfdata_<user>`,
    /// removes it when it exits, and removes what a killed JVM left when the next one starts.
    pub tmp: PathBuf,
    /// The CLI's home directory (`HOME`, `USERPROFILE`), empty but for the seeded configuration:
    /// the CLI's login, the Google Cloud SDK's application default credentials
    /// (`~/.config/gcloud`) and every other file that could hold a credential of the person
    /// running the tests are looked up under the home directory or the three below, so none of
    /// them is found.
    pub home: PathBuf,
    /// `APPDATA`: on Windows the Google libraries look for application default credentials in
    /// `%APPDATA%\gcloud`, and the CLI for its own in `%APPDATA%\firebase`.
    pub appdata: PathBuf,
    /// `LOCALAPPDATA`.
    pub local_appdata: PathBuf,
    /// The CLI's configuration directory (`XDG_CONFIG_HOME`), where it keeps its login and the
    /// seeded configuration.
    pub config: PathBuf,
    /// `XDG_CACHE_HOME`.
    pub cache: PathBuf,
    /// Where the CLI's output goes.
    pub output: PathBuf,
    /// `-Duser.home="<home>"`, for `JAVA_TOOL_OPTIONS`: Java takes its home directory from the
    /// operating system, not from `HOME` or `USERPROFILE` (see the `environment` module). The
    /// quotes keep a path with spaces in one piece; Java's parser of the variable takes the
    /// characters between them as they are.
    pub java_options: OsString,
}

impl Dirs {
    /// Creates the directories for `project` in `temp`. Fails if the directory exists already: it
    /// is never shared.
    pub fn create(temp: &Path, project: &str) -> Result<Self, HarnessError> {
        let root = temp.join(format!("firecraft-emulators-{project}"));
        if root.to_string_lossy().contains('"') {
            return Err(HarnessError::Setup(format!(
                "the temporary directory {} contains a double quote, which Java's options cannot \
                 carry",
                root.display()
            )));
        }
        create_private(&root).map_err(|error| {
            HarnessError::io(&format!("cannot create {}", root.display()), error)
        })?;
        let home = root.join("home");
        let mut java_options = OsString::from("-Duser.home=\"");
        java_options.push(&home);
        java_options.push("\"");
        let dirs = Self {
            java_options,
            tmp: root.join("tmp"),
            appdata: home.join("AppData").join("Roaming"),
            local_appdata: home.join("AppData").join("Local"),
            config: home.join(".config"),
            cache: home.join(".cache"),
            home,
            output: root.join("cli-output.log"),
            root,
        };
        for dir in [
            &dirs.tmp,
            &dirs.config.join("configstore"),
            &dirs.cache,
            &dirs.appdata,
            &dirs.local_appdata,
        ] {
            std::fs::create_dir_all(dir).map_err(|error| {
                HarnessError::io(&format!("cannot create {}", dir.display()), error)
            })?;
        }
        Ok(dirs)
    }

    /// Writes `firebase.json`, the three rules files and the CLI's seeded configuration. With
    /// `named_database`, `firebase.json` has two `firestore` entries, `(default)` with the closed
    /// rules and the named database with rules of its own, which allow reads only, in a fourth
    /// file, `firestore-named.rules`.
    pub fn write_files(
        &self,
        ports: Ports,
        named_database: Option<&str>,
    ) -> Result<(), HarnessError> {
        let host = "127.0.0.1";
        let firestore = match named_database {
            None => json!({ "rules": "firestore.rules" }),
            Some(name) => json!([
                { "database": "(default)", "rules": "firestore.rules" },
                { "database": name, "rules": NAMED_RULES_FILE },
            ]),
        };
        if named_database.is_some() {
            write(&self.root.join(NAMED_RULES_FILE), NAMED_FIRESTORE_RULES)?;
        }
        let mut config = json!({
            "firestore": firestore,
            "database": { "rules": "database.rules.json" },
            "storage": { "rules": "storage.rules" },
            "emulators": {
                "singleProjectMode": true,
                "hub": { "host": host, "port": ports.hub },
                "ui": { "enabled": false },
                "firestore": {
                    "host": host,
                    "port": ports.firestore,
                    "websocketPort": ports.firestore_websocket,
                },
                "auth": { "host": host, "port": ports.auth },
                "database": { "host": host, "port": ports.database },
                "storage": { "host": host, "port": ports.storage },
                "logging": { "host": host, "port": ports.logging },
            },
        });
        // The same text whether or not the build makes `serde_json` keep insertion order.
        config.sort_all_objects();
        // The CLI fetches a "message of the day" from a Google host at every start unless its
        // configuration holds one fetched less than a day ago (firebase-tools
        // `lib/fetchMOTD.js`). Seeding an empty one keeps the CLI off the network; `usage: false`
        // keeps its usage reporting off.
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_millis())
            .unwrap_or_default();
        let configstore = json!({ "motd": { "fetched": millis }, "usage": false });
        let files: [(PathBuf, String); 5] = [
            (self.root.join("firebase.json"), config.to_string()),
            (
                self.root.join("firestore.rules"),
                FIRESTORE_RULES.to_owned(),
            ),
            (
                self.root.join("database.rules.json"),
                DATABASE_RULES.to_owned(),
            ),
            (self.root.join("storage.rules"), STORAGE_RULES.to_owned()),
            (
                self.config.join("configstore").join("firebase-tools.json"),
                configstore.to_string(),
            ),
        ];
        for (path, text) in files {
            write(&path, &text)?;
        }
        Ok(())
    }
}

/// Creates `dir`, which must not exist yet; on macOS and Linux with mode 0700.
fn create_private(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        std::fs::DirBuilder::new().mode(0o700).create(dir)
    }
    #[cfg(not(unix))]
    {
        std::fs::DirBuilder::new().create(dir)
    }
}

fn write(path: &Path, text: &str) -> Result<(), HarnessError> {
    std::fs::write(path, text)
        .map_err(|error| HarnessError::io(&format!("cannot write {}", path.display()), error))
}

#[cfg(test)]
mod tests {
    use super::{Dirs, NAMED_FIRESTORE_RULES, Ports, project_id};

    const PORTS: Ports = Ports {
        hub: 4401,
        firestore: 8081,
        firestore_websocket: 9151,
        auth: 9091,
        database: 9001,
        storage: 9191,
        logging: 4501,
    };

    fn firebase_json(named_database: Option<&str>) -> (String, Vec<String>) {
        let temp = crate::TempDir::new("firecraft-config").unwrap();
        let dirs = Dirs::create(temp.path(), "demo-fc-config").unwrap();
        dirs.write_files(PORTS, named_database).unwrap();
        let text = std::fs::read_to_string(dirs.root.join("firebase.json")).unwrap();
        let mut files: Vec<String> = std::fs::read_dir(&dirs.root)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".rules") || name.ends_with(".rules.json"))
            .collect();
        files.sort();
        if let Some(name) = named_database {
            let rules = std::fs::read_to_string(dirs.root.join("firestore-named.rules")).unwrap();
            assert_eq!(rules, NAMED_FIRESTORE_RULES, "{name}");
        }
        (text, files)
    }

    /// The configuration every suite but experiment E1's gets, byte for byte as before the
    /// option for a named database existed.
    #[test]
    fn the_default_configuration_has_one_firestore_entry() {
        crate::covers!("QA-050");
        let (text, files) = firebase_json(None);
        assert_eq!(
            text,
            r#"{"database":{"rules":"database.rules.json"},"emulators":{"auth":{"host":"127.0.0.1","port":9091},"database":{"host":"127.0.0.1","port":9001},"firestore":{"host":"127.0.0.1","port":8081,"websocketPort":9151},"hub":{"host":"127.0.0.1","port":4401},"logging":{"host":"127.0.0.1","port":4501},"singleProjectMode":true,"storage":{"host":"127.0.0.1","port":9191},"ui":{"enabled":false}},"firestore":{"rules":"firestore.rules"},"storage":{"rules":"storage.rules"}}"#
        );
        assert_eq!(
            files,
            ["database.rules.json", "firestore.rules", "storage.rules"]
        );
    }

    /// With a named database, `firestore` is a list of two entries, each with its own rules file,
    /// and nothing else changes.
    #[test]
    fn a_named_database_adds_a_second_firestore_entry_with_its_own_rules() {
        crate::covers!("QA-050");
        let (default, _) = firebase_json(None);
        let (text, files) = firebase_json(Some("named-db"));
        let mut config: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            config["firestore"],
            serde_json::json!([
                { "database": "(default)", "rules": "firestore.rules" },
                { "database": "named-db", "rules": "firestore-named.rules" },
            ])
        );
        let mut expected: serde_json::Value = serde_json::from_str(&default).unwrap();
        config["firestore"] = serde_json::Value::Null;
        expected["firestore"] = serde_json::Value::Null;
        assert_eq!(config, expected);
        assert_eq!(
            files,
            [
                "database.rules.json",
                "firestore-named.rules",
                "firestore.rules",
                "storage.rules"
            ]
        );
    }

    #[test]
    fn project_ids_are_demo_ids_and_differ() {
        crate::covers!("QA-050");
        let a = project_id();
        let b = project_id();
        assert_ne!(a, b);
        for id in [a, b] {
            assert!(id.starts_with("demo-"), "{id}");
            assert!((6..=30).contains(&id.len()), "{id}");
            assert!(
                id.bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-'),
                "{id}"
            );
        }
    }

    #[test]
    fn the_seven_ports_differ() {
        crate::covers!("QA-050");
        let ports = Ports::free().unwrap();
        let mut all = [
            ports.hub,
            ports.firestore,
            ports.firestore_websocket,
            ports.auth,
            ports.database,
            ports.storage,
            ports.logging,
        ];
        all.sort_unstable();
        assert!(all.windows(2).all(|pair| pair[0] != pair[1]), "{all:?}");
    }

    /// The operating system may give a port again as soon as it is released, so the ports of an
    /// attempt that found one taken are named, and none of them is given to the next.
    #[test]
    fn the_ports_of_a_new_attempt_are_none_of_those_tried() {
        crate::covers!("QA-050", "QA-055");
        let mut tried = Vec::new();
        for _ in 0..8 {
            let ports = Ports::free_but(&tried).unwrap().all();
            assert!(
                ports.iter().all(|port| !tried.contains(port)),
                "{ports:?} among {tried:?}"
            );
            tried.extend(ports);
        }
    }
}
