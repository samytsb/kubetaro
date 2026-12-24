//! What the app does with the keyring of a Linux desktop: find the item of the key,
//! unlock it, read it, replace it, delete it. The D-Bus calls are behind
//! [`SecretService`] (`linux.rs`), so that these steps are tested on every system.

use kd_shell::ApiKey;
use kd_shell::assistant::KeyStoreError;

/// The calls of the Secret Service the steps need. A path is the D-Bus path of an item or
/// of a collection. A call that has to ask the user waits for the answer, and is
/// [`KeyStoreError::Denied`] when they close the question.
pub trait SecretService {
    /// The items of the key: those that can be read now, then the locked ones.
    fn items(&self) -> Result<(Vec<String>, Vec<String>), KeyStoreError>;
    /// Unlocks an item or a collection (nothing is asked when it is not locked).
    fn unlock(&self, path: &str) -> Result<(), KeyStoreError>;
    /// The collection new items go to, when the user has one.
    fn default_collection(&self) -> Result<Option<String>, KeyStoreError>;
    /// Makes that collection (the service asks the user for its password).
    fn create_default_collection(&self) -> Result<(), KeyStoreError>;
    /// Writes the item of the key in an unlocked collection, over the one it holds.
    fn write(&self, collection: &str, key: &ApiKey) -> Result<(), KeyStoreError>;
    /// The value of an unlocked item.
    fn value(&self, item: &str) -> Result<Vec<u8>, KeyStoreError>;
    /// Deletes an unlocked item.
    fn delete(&self, item: &str) -> Result<(), KeyStoreError>;
}

/// The saved key. A locked keyring is unlocked only when it holds the item: without a
/// saved key, nothing is asked. A value that is not a valid key counts as no key.
pub fn read(service: &impl SecretService) -> Result<Option<ApiKey>, KeyStoreError> {
    let (unlocked, locked) = service.items()?;
    let item = match (unlocked.first(), locked.first()) {
        (Some(item), _) => item,
        (None, Some(item)) => {
            service.unlock(item)?;
            item
        }
        (None, None) => return Ok(None),
    };
    let value = service.value(item)?;
    Ok(String::from_utf8(value)
        .ok()
        .and_then(|text| ApiKey::new(&text).ok()))
}

/// Saves the key in the default collection, which is made when the user has none.
pub fn save(service: &impl SecretService, key: &ApiKey) -> Result<(), KeyStoreError> {
    let collection = match service.default_collection()? {
        Some(collection) => collection,
        None => {
            service.create_default_collection()?;
            service.default_collection()?.ok_or(KeyStoreError::Denied)?
        }
    };
    service.unlock(&collection)?;
    service.write(&collection, key)
}

/// Deletes every item of the key.
pub fn forget(service: &impl SecretService) -> Result<(), KeyStoreError> {
    let (unlocked, locked) = service.items()?;
    for item in &locked {
        service.unlock(item)?;
    }
    for item in unlocked.iter().chain(&locked) {
        service.delete(item)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use super::*;

    /// A keyring with at most one collection, in memory. It counts its questions.
    #[derive(Default)]
    struct FakeKeyring {
        collection: Cell<bool>,
        locked: Cell<bool>,
        /// The user closes every question.
        dismissed: bool,
        asked: Cell<usize>,
        value: RefCell<Option<Vec<u8>>>,
    }

    impl FakeKeyring {
        fn holding(value: &str, locked: bool) -> FakeKeyring {
            FakeKeyring {
                collection: Cell::new(true),
                locked: Cell::new(locked),
                value: RefCell::new(Some(value.as_bytes().to_vec())),
                ..FakeKeyring::default()
            }
        }

        fn ask(&self) -> Result<(), KeyStoreError> {
            self.asked.set(self.asked.get() + 1);
            if self.dismissed {
                Err(KeyStoreError::Denied)
            } else {
                Ok(())
            }
        }

        fn open(&self) -> Result<(), KeyStoreError> {
            if self.locked.get() {
                Err(KeyStoreError::Denied)
            } else {
                Ok(())
            }
        }

        fn text(&self) -> Option<String> {
            let value = self.value.borrow();
            value
                .as_ref()
                .map(|value| String::from_utf8_lossy(value).into_owned())
        }
    }

    impl SecretService for FakeKeyring {
        fn items(&self) -> Result<(Vec<String>, Vec<String>), KeyStoreError> {
            let items = match self.value.borrow().as_ref() {
                Some(_) => vec!["/login/1".to_string()],
                None => Vec::new(),
            };
            Ok(if self.locked.get() {
                (Vec::new(), items)
            } else {
                (items, Vec::new())
            })
        }

        fn unlock(&self, _path: &str) -> Result<(), KeyStoreError> {
            if self.locked.get() {
                self.ask()?;
                self.locked.set(false);
            }
            Ok(())
        }

        fn default_collection(&self) -> Result<Option<String>, KeyStoreError> {
            Ok(self.collection.get().then(|| "/login".to_string()))
        }

        fn create_default_collection(&self) -> Result<(), KeyStoreError> {
            self.ask()?;
            self.collection.set(true);
            Ok(())
        }

        fn write(&self, collection: &str, key: &ApiKey) -> Result<(), KeyStoreError> {
            assert_eq!(collection, "/login");
            self.open()?;
            let value = key.expose_to_key_store().as_bytes().to_vec();
            *self.value.borrow_mut() = Some(value);
            Ok(())
        }

        fn value(&self, _item: &str) -> Result<Vec<u8>, KeyStoreError> {
            self.open()?;
            self.value.borrow().clone().ok_or(KeyStoreError::Denied)
        }

        fn delete(&self, _item: &str) -> Result<(), KeyStoreError> {
            self.open()?;
            *self.value.borrow_mut() = None;
            Ok(())
        }
    }

    fn key(text: &str) -> ApiKey {
        ApiKey::new(text).expect("a valid key")
    }

    fn read_text(keyring: &FakeKeyring) -> Option<String> {
        let key = read(keyring).expect("read");
        key.map(|key| key.expose_to_key_store().to_string())
    }

    #[test]
    fn an_open_keyring_saves_reads_and_forgets_without_a_question() {
        let keyring = FakeKeyring {
            collection: Cell::new(true),
            ..FakeKeyring::default()
        };
        assert_eq!(read_text(&keyring), None);
        assert_eq!(save(&keyring, &key("kd-witness-1")), Ok(()));
        assert_eq!(save(&keyring, &key("kd-witness-2")), Ok(()));
        assert_eq!(read_text(&keyring).as_deref(), Some("kd-witness-2"));
        assert_eq!(forget(&keyring), Ok(()));
        assert_eq!(forget(&keyring), Ok(()), "no key is not an error");
        assert_eq!(read_text(&keyring), None);
        assert_eq!(keyring.asked.get(), 0);
    }

    #[test]
    fn a_locked_keyring_is_unlocked_only_when_it_is_needed() {
        // Nothing is saved: nothing is asked.
        let empty = FakeKeyring {
            collection: Cell::new(true),
            locked: Cell::new(true),
            ..FakeKeyring::default()
        };
        assert_eq!(read_text(&empty), None);
        assert_eq!(forget(&empty), Ok(()));
        assert_eq!(empty.asked.get(), 0);
        assert_eq!(save(&empty, &key("kd-witness")), Ok(()));
        assert_eq!(empty.asked.get(), 1);

        let keyring = FakeKeyring::holding("kd-witness", true);
        assert_eq!(read_text(&keyring).as_deref(), Some("kd-witness"));
        assert_eq!(keyring.asked.get(), 1);
        let keyring = FakeKeyring::holding("kd-witness", true);
        assert_eq!(forget(&keyring), Ok(()));
        assert_eq!(keyring.text(), None);
    }

    #[test]
    fn a_closed_question_is_a_refusal_and_changes_nothing() {
        let keyring = FakeKeyring {
            dismissed: true,
            ..FakeKeyring::holding("kd-witness", true)
        };
        assert_eq!(read(&keyring).err(), Some(KeyStoreError::Denied));
        assert_eq!(save(&keyring, &key("kd-other")), Err(KeyStoreError::Denied));
        assert_eq!(forget(&keyring), Err(KeyStoreError::Denied));
        assert_eq!(keyring.text().as_deref(), Some("kd-witness"));
    }

    #[test]
    fn a_first_keyring_is_made_when_there_is_none() {
        let keyring = FakeKeyring::default();
        assert_eq!(save(&keyring, &key("kd-witness")), Ok(()));
        assert_eq!(keyring.asked.get(), 1);
        assert_eq!(read_text(&keyring).as_deref(), Some("kd-witness"));
        let refused = FakeKeyring {
            dismissed: true,
            ..FakeKeyring::default()
        };
        assert_eq!(save(&refused, &key("k")), Err(KeyStoreError::Denied));
    }

    #[test]
    fn a_value_that_is_not_a_key_counts_as_none() {
        let keyring = FakeKeyring::holding("two words", false);
        assert_eq!(read_text(&keyring), None);
        let bytes = FakeKeyring::holding("", false);
        *bytes.value.borrow_mut() = Some(vec![0xff, 0xfe]);
        assert_eq!(read_text(&bytes), None);
    }
}
