//! The project ID, the ports and the files of one suite.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher as _, Hasher as _};
use std::net::{Ipv4Addr, TcpListener};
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
    /// gives seven different ports, and released just before the CLI binds them. Another process
    /// could take one in between; the harness then retries with new ports.
    pub fn free() -> Result<Self, HarnessError> {
        let listeners = (0..7)
            .map(|_| TcpListener::bind((Ipv4Addr::LOCALHOST, 0)))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| HarnessError::io("cannot find a free port on 127.0.0.1", error))?;
        let ports = listeners
            .iter()
            .map(|listener| listener.local_addr().map(|address| address.port()))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| HarnessError::io("cannot read a listening port", error))?;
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
    /// `firebase.json` and writes its debug logs.
    pub root: PathBuf,
    /// The CLI's temporary directory (`TMPDIR`, `TEMP`, `TMP`): the hub locator file of KC-019 and
    /// the Storage emulator's blobs (and on Windows the JVMs' performance data) go here instead of
    /// the shared system directory, so that parallel runs do not share them and nothing is left
    /// behind. On macOS and Linux a JVM keeps its performance data in `/tmp/hsperfdata_<user>`,
    /// removes it when it exits, and removes what a killed JVM left when the next one starts.
    pub tmp: PathBuf,
    /// The CLI's configuration directory (`XDG_CONFIG_HOME`), so that it never reads the login
    /// of the developer's own Firebase CLI.
    pub config: PathBuf,
    /// An empty Google Cloud SDK configuration directory (`CLOUDSDK_CONFIG`), so that no
    /// application default credentials are found either.
    pub gcloud: PathBuf,
    /// Where the CLI's output goes.
    pub output: PathBuf,
}

impl Dirs {
    /// Creates the directories for `project`. Fails if the directory exists already: it is never
    /// shared.
    pub fn create(project: &str) -> Result<Self, HarnessError> {
        let root = std::env::temp_dir().join(format!("firecraft-emulators-{project}"));
        std::fs::create_dir(&root).map_err(|error| {
            HarnessError::io(&format!("cannot create {}", root.display()), error)
        })?;
        let dirs = Self {
            tmp: root.join("tmp"),
            config: root.join("config"),
            gcloud: root.join("gcloud"),
            output: root.join("cli-output.log"),
            root,
        };
        for dir in [&dirs.tmp, &dirs.config.join("configstore"), &dirs.gcloud] {
            std::fs::create_dir_all(dir).map_err(|error| {
                HarnessError::io(&format!("cannot create {}", dir.display()), error)
            })?;
        }
        Ok(dirs)
    }

    /// Writes `firebase.json`, the three rules files and the CLI's seeded configuration.
    pub fn write_files(&self, ports: Ports) -> Result<(), HarnessError> {
        let host = "127.0.0.1";
        let config = json!({
            "firestore": { "rules": "firestore.rules" },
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

fn write(path: &Path, text: &str) -> Result<(), HarnessError> {
    std::fs::write(path, text)
        .map_err(|error| HarnessError::io(&format!("cannot write {}", path.display()), error))
}

#[cfg(test)]
mod tests {
    use super::{Ports, project_id};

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
}
