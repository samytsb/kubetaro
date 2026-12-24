//! The Credential Manager of Windows, through `windows-native-keyring-store`: the
//! generic credential `assistant-api-key.kubetaro`, encrypted by Windows for this user.
//!
//! It is written with the `Local` persistence: the default of the library, `Enterprise`,
//! lets the credential follow a roaming profile to other computers.

use std::collections::HashMap;

use kd_shell::assistant::{
    KEYCHAIN_ACCOUNT, KEYCHAIN_SERVICE, KeyPlace, KeyStoreError, log_key_store_error,
};
use kd_shell::{ApiKey, ApiKeyStore};
use keyring_core::api::CredentialStoreApi;
use keyring_core::{Entry, Error};
use windows_native_keyring_store::Store;

/// The Credential Manager of the user.
#[derive(Debug)]
pub struct CredentialManagerStore {
    /// The end of the name of the credential: a test has its own.
    service: String,
}

impl Default for CredentialManagerStore {
    fn default() -> CredentialManagerStore {
        CredentialManagerStore {
            service: KEYCHAIN_SERVICE.to_string(),
        }
    }
}

impl CredentialManagerStore {
    /// The credential of the key. Nothing is read or written yet.
    fn entry(&self) -> Result<Entry, KeyStoreError> {
        let on_this_computer = HashMap::from([("persistence", "Local")]);
        Store::new()
            .and_then(|store| store.build(&self.service, KEYCHAIN_ACCOUNT, Some(&on_this_computer)))
            .map_err(failed("name the credential"))
    }
}

impl ApiKeyStore for CredentialManagerStore {
    /// A value that is not a valid key counts as no key.
    fn read(&self) -> Result<Option<ApiKey>, KeyStoreError> {
        match self.entry()?.get_secret() {
            Ok(value) => Ok(String::from_utf8(value)
                .ok()
                .and_then(|text| ApiKey::new(&text).ok())),
            Err(Error::NoEntry) => Ok(None),
            Err(error) => Err(failed("read")(error)),
        }
    }

    fn save(&self, key: &ApiKey) -> Result<(), KeyStoreError> {
        self.entry()?
            .set_secret(key.expose_to_key_store().as_bytes())
            .map_err(failed("save"))
    }

    fn forget(&self) -> Result<(), KeyStoreError> {
        match self.entry()?.delete_credential() {
            Ok(()) | Err(Error::NoEntry) => Ok(()),
            Err(error) => Err(failed("forget")(error)),
        }
    }

    fn place(&self) -> KeyPlace {
        KeyPlace::CredentialManager
    }
}

/// Logs a failure of `step`, by its kind only: some errors hold the value read.
fn failed(step: &'static str) -> impl FnOnce(Error) -> KeyStoreError {
    move |error| match error {
        // The number Windows answered.
        Error::PlatformFailure(code) => {
            log_key_store_error(step, &code.to_string());
            KeyStoreError::Denied
        }
        // A session without credentials, or a policy that forbids to save any.
        Error::NoStorageAccess(code) => {
            log_key_store_error(step, &code.to_string());
            KeyStoreError::Unavailable
        }
        Error::TooLong(..) => {
            log_key_store_error(step, "longer than Windows accepts");
            KeyStoreError::Denied
        }
        _ => {
            log_key_store_error(step, "another error");
            KeyStoreError::Denied
        }
    }
}

/// These tests use the real Credential Manager, under a name of their own that is deleted
/// even when a test fails: they never touch the key of the app.
#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    /// A credential of this test only, deleted at its end.
    struct TestStore(CredentialManagerStore);

    impl TestStore {
        fn new(test: &str) -> TestStore {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("a clock after 1970");
            let service = format!("kubetaro-{test}-{}-{}", std::process::id(), now.as_nanos());
            TestStore(CredentialManagerStore { service })
        }

        fn text(&self) -> Option<String> {
            let key = self.0.read().expect("read");
            key.map(|key| key.expose_to_key_store().to_string())
        }
    }

    impl Drop for TestStore {
        fn drop(&mut self) {
            let _ = self.0.forget();
        }
    }

    fn key(text: &str) -> ApiKey {
        ApiKey::new(text).expect("a valid key")
    }

    #[test]
    fn the_key_goes_to_the_credential_manager_and_comes_back() {
        let store = TestStore::new("round-trip");
        assert_eq!(store.text(), None);
        assert_eq!(store.0.forget(), Ok(()), "no key is not an error");
        assert_eq!(store.0.save(&key("kd-witness-1")), Ok(()));
        assert_eq!(store.0.save(&key("kd-witness-2")), Ok(()));
        assert_eq!(store.text().as_deref(), Some("kd-witness-2"));
        // It stays on this computer.
        let entry = store.0.entry().expect("the credential");
        let attributes = entry.get_attributes().expect("its attributes");
        assert_eq!(
            attributes.get("persistence").map(String::as_str),
            Some("Local")
        );
        assert_eq!(store.0.forget(), Ok(()));
        assert_eq!(store.text(), None);
    }

    /// Windows takes 2,560 bytes: a longer key is refused, and the saved one stays.
    #[test]
    fn a_key_longer_than_windows_accepts_is_refused() {
        let store = TestStore::new("too-long");
        assert_eq!(store.0.save(&key("kd-witness")), Ok(()));
        let long = key(&"k".repeat(3_000));
        assert_eq!(store.0.save(&long), Err(KeyStoreError::Denied));
        assert_eq!(store.text().as_deref(), Some("kd-witness"));
    }
}
