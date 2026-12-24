//! The key store the app uses over the one of the system.
//!
//! - The system is asked once per run: what it answered stays in memory, so that a
//!   question never waits for a keyring twice, nor asks the user twice.
//! - When the system cannot save the key (no keyring, a keyring that stays locked), the
//!   user may keep it in memory until the app quits ([`ApiKeyStore::keep_for_run`]). It is
//!   never written: there is no file to fall back to.

use std::fmt;
use std::sync::{Arc, Mutex};

use crate::assistant::{ApiKey, ApiKeyStore, KeyPlace, KeyStoreError, lock};

/// The store of the system, asked once per run, and beside it the key kept in memory
/// until the app quits.
pub struct AppKeyStore {
    /// The store of the system.
    system: Arc<dyn ApiKeyStore>,
    /// `None` until the system first answered; then what it holds. Held while the system
    /// is asked, so its calls run one at a time.
    saved: Mutex<Option<Option<ApiKey>>>,
    /// The key kept for this run only. Never held while the system is asked:
    /// [`ApiKeyStore::kept_for_run`] is called on the UI thread.
    run: Mutex<Option<ApiKey>>,
}

impl AppKeyStore {
    /// The store of the app over `system`, which is not asked yet.
    pub fn new(system: Arc<dyn ApiKeyStore>) -> AppKeyStore {
        AppKeyStore {
            system,
            saved: Mutex::new(None),
            run: Mutex::new(None),
        }
    }
}

impl fmt::Debug for AppKeyStore {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AppKeyStore")
            .field("system", &self.system)
            .field("kept_for_run", &self.kept_for_run())
            .finish()
    }
}

/// Logs what the system refused: the step and the reason, which never hold the key.
fn refused<T>(step: &'static str, answer: Result<T, KeyStoreError>) -> Result<T, KeyStoreError> {
    if let Err(error) = &answer {
        tracing::warn!(step, %error, "the key store of the system failed");
    }
    answer
}

impl ApiKeyStore for AppKeyStore {
    /// The key kept for this run, else the saved one.
    fn read(&self) -> Result<Option<ApiKey>, KeyStoreError> {
        if let Some(key) = lock(&self.run).as_ref() {
            return Ok(Some(key.clone()));
        }
        let mut saved = lock(&self.saved);
        if let Some(known) = saved.as_ref() {
            return Ok(known.clone());
        }
        // A failure is not kept: the next question asks again (a keyring unlocked since).
        let key = refused("read", self.system.read())?;
        *saved = Some(key.clone());
        Ok(key)
    }

    /// Saves in the store of the system; a key kept for this run is then dropped.
    fn save(&self, key: &ApiKey) -> Result<(), KeyStoreError> {
        let mut saved = lock(&self.saved);
        refused("save", self.system.save(key))?;
        *saved = Some(Some(key.clone()));
        *lock(&self.run) = None;
        Ok(())
    }

    /// Forgets the key in use: the one kept for this run alone, without asking the
    /// system, else the saved one.
    fn forget(&self) -> Result<(), KeyStoreError> {
        if lock(&self.run).take().is_some() {
            return Ok(());
        }
        let mut saved = lock(&self.saved);
        refused("forget", self.system.forget())?;
        *saved = Some(None);
        Ok(())
    }

    fn place(&self) -> KeyPlace {
        self.system.place()
    }

    fn keep_for_run(&self, key: &ApiKey) -> Result<(), KeyStoreError> {
        *lock(&self.run) = Some(key.clone());
        Ok(())
    }

    fn kept_for_run(&self) -> bool {
        lock(&self.run).is_some()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::assistant::MemoryKeyStore;

    /// A fake store of a system: it counts its calls, and fails while `failure` is set.
    #[derive(Debug, Default)]
    struct FakeSystem {
        store: MemoryKeyStore,
        calls: AtomicUsize,
        failure: Mutex<Option<KeyStoreError>>,
    }

    impl FakeSystem {
        fn holding(text: &str) -> FakeSystem {
            FakeSystem {
                store: MemoryKeyStore::holding(key(text)),
                ..FakeSystem::default()
            }
        }

        fn failing(failure: KeyStoreError) -> FakeSystem {
            FakeSystem {
                failure: Mutex::new(Some(failure)),
                ..FakeSystem::default()
            }
        }

        fn fail(&self, failure: Option<KeyStoreError>) {
            *lock(&self.failure) = failure;
        }

        fn calls(&self) -> usize {
            self.calls.load(Ordering::SeqCst)
        }

        fn answer(&self) -> Result<(), KeyStoreError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            lock(&self.failure).map_or(Ok(()), Err)
        }
    }

    impl ApiKeyStore for FakeSystem {
        fn read(&self) -> Result<Option<ApiKey>, KeyStoreError> {
            self.answer()?;
            self.store.read()
        }

        fn save(&self, key: &ApiKey) -> Result<(), KeyStoreError> {
            self.answer()?;
            self.store.save(key)
        }

        fn forget(&self) -> Result<(), KeyStoreError> {
            self.answer()?;
            self.store.forget()
        }

        fn place(&self) -> KeyPlace {
            KeyPlace::Keyring
        }
    }

    fn key(text: &str) -> ApiKey {
        ApiKey::new(text).expect("a valid key")
    }

    /// The text of `store.read()`.
    fn read_text(store: &dyn ApiKeyStore) -> Option<String> {
        let key = store.read().expect("read");
        key.map(|key| key.expose().to_string())
    }

    #[test]
    fn the_system_is_asked_once_per_run() {
        let system = Arc::new(FakeSystem::holding("kd-witness-saved"));
        let app = AppKeyStore::new(system.clone());
        assert_eq!(app.place(), KeyPlace::Keyring);
        assert_eq!(system.calls(), 0, "nothing is asked before a question");
        assert_eq!(read_text(&app).as_deref(), Some("kd-witness-saved"));
        assert_eq!(read_text(&app).as_deref(), Some("kd-witness-saved"));
        assert_eq!(system.calls(), 1);
        // The copy follows what is saved and forgotten.
        assert!(app.save(&key("kd-witness-new")).is_ok());
        assert_eq!(read_text(&app).as_deref(), Some("kd-witness-new"));
        assert!(app.forget().is_ok());
        assert_eq!(read_text(&app), None);
        assert_eq!(system.calls(), 3);
        assert_eq!(read_text(&system.store), None);
    }

    #[test]
    fn a_failure_is_not_kept() {
        let system = Arc::new(FakeSystem::holding("kd-witness-saved"));
        system.fail(Some(KeyStoreError::Denied));
        let app = AppKeyStore::new(system.clone());
        assert_eq!(app.read().err(), Some(KeyStoreError::Denied));
        // The user unlocked the keyring: the next question finds the key.
        system.fail(None);
        assert_eq!(read_text(&app).as_deref(), Some("kd-witness-saved"));
        // A refused save or forget changes nothing.
        system.fail(Some(KeyStoreError::Denied));
        assert_eq!(app.save(&key("k")), Err(KeyStoreError::Denied));
        assert_eq!(app.forget(), Err(KeyStoreError::Denied));
        assert_eq!(read_text(&app).as_deref(), Some("kd-witness-saved"));
    }

    #[test]
    fn without_a_store_the_key_stays_in_memory_and_only_there() {
        let system = Arc::new(FakeSystem::failing(KeyStoreError::Unavailable));
        let app = AppKeyStore::new(system.clone());
        let typed = key("kd-witness-typed");
        // Saving never falls back by itself: the user is asked first.
        assert_eq!(app.save(&typed), Err(KeyStoreError::Unavailable));
        assert!(!app.kept_for_run());
        assert!(app.read().is_err());

        assert!(app.keep_for_run(&typed).is_ok());
        assert!(app.kept_for_run());
        let asked = system.calls();
        assert_eq!(read_text(&app).as_deref(), Some("kd-witness-typed"));
        assert_eq!(system.calls(), asked, "the system is not asked any more");
        assert_eq!(read_text(&system.store), None, "nothing went to the system");
        let debug = format!("{app:?}");
        assert!(!debug.contains("kd-witness"), "{debug}");

        assert!(app.forget().is_ok());
        assert!(!app.kept_for_run());
        assert_eq!(system.calls(), asked);
    }

    #[test]
    fn a_key_kept_for_the_run_hides_the_saved_one_until_it_goes() {
        let system = Arc::new(FakeSystem::holding("kd-witness-saved"));
        let app = AppKeyStore::new(system.clone());
        assert!(app.keep_for_run(&key("kd-witness-run")).is_ok());
        assert_eq!(read_text(&app).as_deref(), Some("kd-witness-run"));
        // Forgetting drops the key in use: the saved one is still there, and is next.
        assert!(app.forget().is_ok());
        assert_eq!(read_text(&app).as_deref(), Some("kd-witness-saved"));
        // Saving at last drops the one in memory.
        assert!(app.keep_for_run(&key("kd-witness-run")).is_ok());
        assert!(app.save(&key("kd-witness-new")).is_ok());
        assert!(!app.kept_for_run());
        assert_eq!(read_text(&app).as_deref(), Some("kd-witness-new"));
    }
}
