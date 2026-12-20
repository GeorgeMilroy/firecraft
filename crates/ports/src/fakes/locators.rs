//! A fake of `HubLocators`: a temporary directory held in memory.

use std::sync::{Arc, Mutex};

use firecraft_model::Error;

use super::{Faults, lock};
use crate::locators::{
    HubLocators, LocatorFile, MAX_LOCATOR_BYTES, MAX_LOCATOR_FILES, locator_project,
};
use crate::maybe_send::BoxFuture;

/// One entry of the fake directory.
#[derive(Clone, Debug)]
struct Entry {
    name: String,
    bytes: Vec<u8>,
    regular: bool,
}

/// A [`HubLocators`] over a directory held in memory. It applies the rules of the port as an
/// adapter must: only names of the locator form, only regular files, only files within
/// [`MAX_LOCATOR_BYTES`], at most [`MAX_LOCATOR_FILES`]; the entry added last counts as the most
/// recently changed.
#[derive(Clone, Debug, Default)]
pub struct FakeHubLocators {
    entries: Arc<Mutex<Vec<Entry>>>,
    faults: Faults,
}

impl FakeHubLocators {
    /// The operation name of `read`, for [`Faults::fail_next`].
    pub const READ: &'static str = "read";

    /// An empty directory.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The fault queue.
    #[must_use]
    pub const fn faults(&self) -> &Faults {
        &self.faults
    }

    /// Adds a regular file called `name` holding `bytes`.
    pub fn add_file(&self, name: &str, bytes: impl Into<Vec<u8>>) {
        lock(&self.entries).push(Entry {
            name: name.to_owned(),
            bytes: bytes.into(),
            regular: true,
        });
    }

    /// Adds an entry called `name` that is not a regular file: a link, or a directory. Its bytes
    /// stand for what a link would lead to, which must never be read.
    pub fn add_other(&self, name: &str, bytes: impl Into<Vec<u8>>) {
        lock(&self.entries).push(Entry {
            name: name.to_owned(),
            bytes: bytes.into(),
            regular: false,
        });
    }

    /// Removes every entry called `name`.
    pub fn remove(&self, name: &str) {
        lock(&self.entries).retain(|entry| entry.name != name);
    }
}

impl HubLocators for FakeHubLocators {
    fn read(&self) -> BoxFuture<'_, Result<Vec<LocatorFile>, Error>> {
        let result = if let Some(error) = self.faults.take(Self::READ) {
            Err(error)
        } else {
            let entries = lock(&self.entries);
            Ok(entries
                .iter()
                .rev()
                .filter(|entry| entry.regular && entry.bytes.len() <= MAX_LOCATOR_BYTES)
                .filter_map(|entry| {
                    locator_project(&entry.name)
                        .map(|project| LocatorFile::new(project.to_owned(), entry.bytes.clone()))
                })
                .take(MAX_LOCATOR_FILES)
                .collect())
        };
        Box::pin(async move { result })
    }
}

#[cfg(test)]
mod tests {
    use super::FakeHubLocators;
    use crate::fakes::block_on;
    use crate::locators::{HubLocators, MAX_LOCATOR_BYTES, MAX_LOCATOR_FILES};
    use firecraft_model::{Category, Error, error_code};
    use firecraft_testkit::covers;

    #[test]
    fn the_fake_keeps_the_rules_of_the_port() {
        covers!("ARC-020");
        let locators = FakeHubLocators::new();
        locators.add_file("hub-demo-a.json", b"{}".to_vec());
        locators.add_other("hub-demo-link.json", b"{}".to_vec());
        locators.add_file("hub-demo-big.json", vec![b' '; MAX_LOCATOR_BYTES + 1]);
        locators.add_file("other.json", b"{}".to_vec());
        locators.add_file("hub-demo-b.json", b"[]".to_vec());
        let read = block_on(locators.read()).unwrap().unwrap();
        let projects: Vec<&str> = read.iter().map(|file| file.project()).collect();
        assert_eq!(projects, ["demo-b", "demo-a"]);
        assert_eq!(read[0].bytes(), b"[]");

        for index in 0..(MAX_LOCATOR_FILES + 5) {
            locators.add_file(&format!("hub-demo-{index}.json"), b"{}".to_vec());
        }
        let read = block_on(locators.read()).unwrap().unwrap();
        assert_eq!(read.len(), MAX_LOCATOR_FILES);
        assert_eq!(read[0].project(), format!("demo-{}", MAX_LOCATOR_FILES + 4));

        locators.faults().fail_next(
            FakeHubLocators::READ,
            Error::new(Category::Internal, error_code!("fake.locators")),
        );
        assert!(block_on(locators.read()).unwrap().is_err());
    }
}
