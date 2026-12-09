//! The settings of the cluster assistant: the base URL and the model (in the preferences,
//! [`AssistantPrefs`]), the API key (in the macOS Keychain, behind [`ApiKeyStore`]), and
//! their checks.
//!
//! The key is typed once in the settings dialog and never shown again. It is never
//! written to a file, a log, the diagnostic report or `preferences.toml`, and it is never
//! in a `Command` or an `Event`: the live host reads it from the store when a question
//! starts. [`ApiKeyStore`] is blocking (the Keychain may ask the user): never call it on
//! the UI thread.
//!
//! Only `crates/ui-dioxus/src/main.rs` builds the Keychain store
//! ([`system_key_store`]); `LiveConfig::new`, the `kd` binary and every test keep a
//! [`MemoryKeyStore`].
//!
//! The Keychain item is the one of [`KEYCHAIN_SERVICE`]. A key saved before the rename
//! to Kubetaro is in the item of [`OLD_KEYCHAIN_SERVICE`]: [`MovedKeyStore`] copies it to
//! the new item at its first read and keeps the old item until "Oublier", which deletes
//! both (the user can also delete it in Keychain Access).

use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard};

use kd_api::Code;
use kd_api::codes::{Params, param};
use secrecy::{ExposeSecret, SecretString};
use thiserror::Error;

/// The Keychain account of the key (the service is [`KEYCHAIN_SERVICE`]).
pub const KEYCHAIN_ACCOUNT: &str = "assistant-api-key";

/// The Keychain service of the key: the name of the app folders.
pub const KEYCHAIN_SERVICE: &str = crate::settings::APP_DIR_NAME;

/// The Keychain service of the key before the rename to Kubetaro, read once to copy the
/// key ([`MovedKeyStore`]).
pub const OLD_KEYCHAIN_SERVICE: &str = crate::migration::OLD_APP_DIR_NAME;

/// The longest API key, in bytes.
pub const MAX_KEY_BYTES: usize = 4_096;

/// The longest base URL, in characters.
pub const MAX_URL_CHARS: usize = 2_048;

/// The longest model name, in characters.
pub const MAX_MODEL_CHARS: usize = 200;

/// The assistant part of the preferences (`[assistant]` of `preferences.toml`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct AssistantPrefs {
    /// The base URL of the OpenAI-compatible server (`https://llm.example/v1`), checked
    /// again each time it is used ([`check_base_url`]).
    pub base_url: Option<String>,
    /// The model name ([`check_model`]).
    pub model: Option<String>,
    /// Whether a key was saved in the key store (the key itself is never here).
    pub key_saved: bool,
}

impl AssistantPrefs {
    /// Whether nothing is set (the `[assistant]` table is then left out of the file).
    pub fn is_empty(&self) -> bool {
        self.base_url.is_none() && self.model.is_none() && !self.key_saved
    }
}

/// The API key of the assistant server. Its `Debug` form is `ApiKey([REDACTED])`.
#[derive(Clone)]
pub struct ApiKey(SecretString);

/// Why a typed key is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum KeyProblem {
    /// Nothing typed.
    #[error("the key is empty")]
    Empty,
    /// Longer than [`MAX_KEY_BYTES`].
    #[error("the key is too long")]
    TooLong,
    /// A character outside visible ASCII (so it would not be a valid header value).
    #[error("the key holds a character that is not visible ASCII")]
    BadCharacter,
}

impl ApiKey {
    /// The key typed by the user: trimmed, 1 to [`MAX_KEY_BYTES`] bytes of visible ASCII
    /// (`0x21..=0x7E`), so that it is a valid header value.
    pub fn new(text: &str) -> Result<ApiKey, KeyProblem> {
        let text = text.trim();
        if text.is_empty() {
            return Err(KeyProblem::Empty);
        }
        if text.len() > MAX_KEY_BYTES {
            return Err(KeyProblem::TooLong);
        }
        if !text.bytes().all(|byte| (0x21..=0x7e).contains(&byte)) {
            return Err(KeyProblem::BadCharacter);
        }
        Ok(ApiKey(SecretString::from(text.to_string())))
    }

    /// The key, for the `Authorization` header only.
    pub(crate) fn expose(&self) -> &str {
        self.0.expose_secret()
    }
}

impl fmt::Debug for ApiKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ApiKey([REDACTED])")
    }
}

/// Why the key store failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum KeyStoreError {
    /// There is no key store on this system (off macOS).
    #[error("no key store on this system")]
    Unavailable,
    /// The Keychain refused (an `OSStatus`, for example when the user denied access).
    #[error("the Keychain refused (status {status})")]
    Refused {
        /// The `OSStatus`.
        status: i32,
    },
}

impl KeyStoreError {
    /// The code shown: `assistant.keychain_failed` (with `status` when refused).
    pub fn code(&self) -> (Code, Params) {
        let mut params = Params::new();
        if let KeyStoreError::Refused { status } = self {
            params.insert(param::STATUS.to_string(), status.to_string());
        }
        (Code::AssistantKeychainFailed, params)
    }
}

/// Where the API key is kept. Blocking: never call it on the UI thread.
pub trait ApiKeyStore: Send + Sync + fmt::Debug + 'static {
    /// The saved key, `None` when there is none.
    fn read(&self) -> Result<Option<ApiKey>, KeyStoreError>;
    /// Saves `key`, replacing the saved one.
    fn save(&self, key: &ApiKey) -> Result<(), KeyStoreError>;
    /// Forgets the saved key (no key is not an error).
    fn forget(&self) -> Result<(), KeyStoreError>;
}

/// Locks `mutex`, going on after a panic of another holder.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A key store in memory: the default of `LiveConfig::new` and of the tests.
#[derive(Default)]
pub struct MemoryKeyStore {
    key: Mutex<Option<ApiKey>>,
}

impl MemoryKeyStore {
    /// A store already holding `key`.
    pub fn holding(key: ApiKey) -> MemoryKeyStore {
        MemoryKeyStore {
            key: Mutex::new(Some(key)),
        }
    }
}

impl fmt::Debug for MemoryKeyStore {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("MemoryKeyStore")
            .field("holds_key", &lock(&self.key).is_some())
            .finish()
    }
}

impl ApiKeyStore for MemoryKeyStore {
    fn read(&self) -> Result<Option<ApiKey>, KeyStoreError> {
        Ok(lock(&self.key).clone())
    }

    fn save(&self, key: &ApiKey) -> Result<(), KeyStoreError> {
        *lock(&self.key) = Some(key.clone());
        Ok(())
    }

    fn forget(&self) -> Result<(), KeyStoreError> {
        *lock(&self.key) = None;
        Ok(())
    }
}

/// The login Keychain of macOS: the item of one service ([`KEYCHAIN_SERVICE`], or
/// [`OLD_KEYCHAIN_SERVICE`] to read the key saved before the rename), account
/// [`KEYCHAIN_ACCOUNT`]. The key is read once per run and kept in memory; `save` and
/// `forget` update that copy.
#[cfg(target_os = "macos")]
pub struct KeychainStore {
    /// The Keychain service of the item.
    service: &'static str,
    /// `None` until the first successful read; then what the Keychain holds.
    cache: Mutex<Option<Option<ApiKey>>>,
}

#[cfg(target_os = "macos")]
impl KeychainStore {
    /// The item of `service`, not read yet.
    pub fn new(service: &'static str) -> KeychainStore {
        KeychainStore {
            service,
            cache: Mutex::new(None),
        }
    }
}

/// `errSecItemNotFound`.
#[cfg(target_os = "macos")]
const ITEM_NOT_FOUND: i32 = -25_300;

#[cfg(target_os = "macos")]
impl fmt::Debug for KeychainStore {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("KeychainStore")
            .field("service", &self.service)
            .finish()
    }
}

#[cfg(target_os = "macos")]
impl ApiKeyStore for KeychainStore {
    fn read(&self) -> Result<Option<ApiKey>, KeyStoreError> {
        let mut cache = lock(&self.cache);
        if let Some(known) = cache.as_ref() {
            return Ok(known.clone());
        }
        let key = match security_framework::passwords::get_generic_password(
            self.service,
            KEYCHAIN_ACCOUNT,
        ) {
            // A saved value that is not a valid key counts as no key.
            Ok(bytes) => String::from_utf8(bytes)
                .ok()
                .and_then(|text| ApiKey::new(&text).ok()),
            Err(error) if error.code() == ITEM_NOT_FOUND => None,
            Err(error) => {
                return Err(KeyStoreError::Refused {
                    status: error.code(),
                });
            }
        };
        *cache = Some(key.clone());
        Ok(key)
    }

    fn save(&self, key: &ApiKey) -> Result<(), KeyStoreError> {
        let mut cache = lock(&self.cache);
        security_framework::passwords::set_generic_password(
            self.service,
            KEYCHAIN_ACCOUNT,
            key.expose().as_bytes(),
        )
        .map_err(|error| KeyStoreError::Refused {
            status: error.code(),
        })?;
        *cache = Some(Some(key.clone()));
        Ok(())
    }

    fn forget(&self) -> Result<(), KeyStoreError> {
        let mut cache = lock(&self.cache);
        match security_framework::passwords::delete_generic_password(self.service, KEYCHAIN_ACCOUNT)
        {
            Ok(()) => {}
            Err(error) if error.code() == ITEM_NOT_FOUND => {}
            Err(error) => {
                return Err(KeyStoreError::Refused {
                    status: error.code(),
                });
            }
        }
        *cache = Some(None);
        Ok(())
    }
}

/// The key store of a system without one (off macOS): no key, and saving fails.
#[derive(Debug, Default)]
pub struct UnavailableKeyStore;

impl ApiKeyStore for UnavailableKeyStore {
    fn read(&self) -> Result<Option<ApiKey>, KeyStoreError> {
        Ok(None)
    }

    fn save(&self, _key: &ApiKey) -> Result<(), KeyStoreError> {
        Err(KeyStoreError::Unavailable)
    }

    fn forget(&self) -> Result<(), KeyStoreError> {
        Err(KeyStoreError::Unavailable)
    }
}

/// A key store over the one of the old name: a key that only the old store holds is
/// copied to the new store at its first read, then returned. The old key stays where it
/// is (the least destructive choice; the user can delete it in Keychain Access). Saving
/// changes the new store only; forgetting deletes both keys, so a forgotten key is never
/// copied back.
pub struct MovedKeyStore {
    /// The store of Kubetaro.
    new: Arc<dyn ApiKeyStore>,
    /// The store of the old name: read, and emptied by `forget`.
    old: Arc<dyn ApiKeyStore>,
}

impl MovedKeyStore {
    /// The store `new`, filled from `old` at its first read when it holds no key.
    pub fn new(new: Arc<dyn ApiKeyStore>, old: Arc<dyn ApiKeyStore>) -> MovedKeyStore {
        MovedKeyStore { new, old }
    }
}

impl fmt::Debug for MovedKeyStore {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("MovedKeyStore")
            .field("new", &self.new)
            .field("old", &self.old)
            .finish()
    }
}

impl ApiKeyStore for MovedKeyStore {
    fn read(&self) -> Result<Option<ApiKey>, KeyStoreError> {
        if let Some(key) = self.new.read()? {
            return Ok(Some(key));
        }
        let Some(key) = self.old.read()? else {
            return Ok(None);
        };
        // A copy that fails is tried again at the next read; the key still serves this
        // read. The log line never holds the key.
        match self.new.save(&key) {
            Ok(()) => tracing::info!("assistant key copied from the old Keychain item"),
            Err(error) => {
                tracing::warn!(%error, "assistant key not copied from the old Keychain item");
            }
        }
        Ok(Some(key))
    }

    fn save(&self, key: &ApiKey) -> Result<(), KeyStoreError> {
        self.new.save(key)
    }

    fn forget(&self) -> Result<(), KeyStoreError> {
        // The old key goes first: when that fails, the new key is still there and the
        // old one is never the only copy left.
        self.old.forget()?;
        self.new.forget()
    }
}

/// The key store of this system: on macOS the Keychain item of [`KEYCHAIN_SERVICE`],
/// filled from the one of [`OLD_KEYCHAIN_SERVICE`] ([`MovedKeyStore`]); else
/// [`UnavailableKeyStore`]. Only the UI `main` calls it.
pub fn system_key_store() -> Arc<dyn ApiKeyStore> {
    #[cfg(target_os = "macos")]
    {
        Arc::new(MovedKeyStore::new(
            Arc::new(KeychainStore::new(KEYCHAIN_SERVICE)),
            Arc::new(KeychainStore::new(OLD_KEYCHAIN_SERVICE)),
        ))
    }
    #[cfg(not(target_os = "macos"))]
    {
        Arc::new(UnavailableKeyStore)
    }
}

/// Why a base URL is refused (all shown with one message).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum UrlProblem {
    /// Nothing typed.
    #[error("the URL is empty")]
    Empty,
    /// Neither `https://` nor `http://`.
    #[error("the URL must start with https://")]
    Scheme,
    /// `http://` to a host other than `127.0.0.1`, `localhost` or `[::1]`.
    #[error("plain http is allowed for the local host only")]
    PlainHttp,
    /// No host, a host with a character a host cannot hold, or a whitespace or control
    /// character anywhere.
    #[error("the host is not valid")]
    Host,
    /// A port that is not 1 to 65535.
    #[error("the port is not valid")]
    Port,
    /// A `@` (user information).
    #[error("the URL holds user information")]
    UserInfo,
    /// A `?` or a `#`.
    #[error("the URL holds a query or a fragment")]
    QueryOrFragment,
    /// Longer than [`MAX_URL_CHARS`].
    #[error("the URL is too long")]
    TooLong,
}

/// Checks a base URL; returns it normalized (trimmed, lower-case scheme, no trailing
/// `/`). `https://`, or `http://` only for `127.0.0.1`, `localhost` or `[::1]`; a host and
/// an optional port 1 to 65535; no user information, query or fragment.
pub fn check_base_url(text: &str) -> Result<String, UrlProblem> {
    let text = text.trim();
    if text.is_empty() {
        return Err(UrlProblem::Empty);
    }
    if text.chars().count() > MAX_URL_CHARS {
        return Err(UrlProblem::TooLong);
    }
    if text.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(UrlProblem::Host);
    }
    let (scheme, rest) = text.split_once("://").ok_or(UrlProblem::Scheme)?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "https" && scheme != "http" {
        return Err(UrlProblem::Scheme);
    }
    if rest.contains('@') {
        return Err(UrlProblem::UserInfo);
    }
    if rest.contains(['?', '#']) {
        return Err(UrlProblem::QueryOrFragment);
    }
    let (authority, path) = match rest.find('/') {
        Some(slash) => rest.split_at(slash),
        None => (rest, ""),
    };
    let (host, port) = split_host_port(authority)?;
    if let Some(port) = port {
        let valid = !port.is_empty()
            && port.bytes().all(|byte| byte.is_ascii_digit())
            && port.parse::<u16>().is_ok_and(|port| port >= 1);
        if !valid {
            return Err(UrlProblem::Port);
        }
    }
    let local = host == "127.0.0.1" || host.eq_ignore_ascii_case("localhost") || host == "[::1]";
    if scheme == "http" && !local {
        return Err(UrlProblem::PlainHttp);
    }
    Ok(format!(
        "{scheme}://{authority}{}",
        path.trim_end_matches('/')
    ))
}

/// The host and the port text of an authority (`host`, `host:port`, `[v6]`, `[v6]:port`).
fn split_host_port(authority: &str) -> Result<(&str, Option<&str>), UrlProblem> {
    let (host, port) = if authority.starts_with('[') {
        let close = authority.find(']').ok_or(UrlProblem::Host)?;
        let (host, after) = authority.split_at(close + 1);
        let inner = &host[1..host.len() - 1];
        if inner.is_empty()
            || !inner
                .chars()
                .all(|c| c.is_ascii_hexdigit() || c == ':' || c == '.')
        {
            return Err(UrlProblem::Host);
        }
        match after {
            "" => (host, None),
            _ => (host, Some(after.strip_prefix(':').ok_or(UrlProblem::Host)?)),
        }
    } else {
        let (host, port) = match authority.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        };
        let valid = !host.is_empty()
            && host
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.' || c == '_');
        if !valid {
            return Err(UrlProblem::Host);
        }
        (host, port)
    };
    Ok((host, port))
}

/// Why a model name is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ModelProblem {
    /// Nothing typed.
    #[error("the model is empty")]
    Empty,
    /// Longer than [`MAX_MODEL_CHARS`].
    #[error("the model name is too long")]
    TooLong,
    /// A control character.
    #[error("the model name holds a control character")]
    BadCharacter,
}

/// Checks a model name; returns it trimmed: 1 to [`MAX_MODEL_CHARS`] characters, no
/// control character.
pub fn check_model(text: &str) -> Result<String, ModelProblem> {
    let text = text.trim();
    if text.is_empty() {
        return Err(ModelProblem::Empty);
    }
    if text.chars().count() > MAX_MODEL_CHARS {
        return Err(ModelProblem::TooLong);
    }
    if text.chars().any(char::is_control) {
        return Err(ModelProblem::BadCharacter);
    }
    Ok(text.to_string())
}

/// Whether the assistant is set up: a valid base URL, a valid model and a saved key.
pub fn is_configured(preferences: &AssistantPrefs) -> bool {
    checked_settings(preferences).is_ok() && preferences.key_saved
}

/// The base URL and the model of the preferences, checked.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct CheckedSettings {
    /// The normalized base URL.
    pub(crate) base_url: String,
    /// The model.
    pub(crate) model: String,
}

/// The settings of `preferences`, or the code that refuses them: `not_configured`
/// (a value missing, or a model that fails its check) or `invalid_url`.
pub(crate) fn checked_settings(preferences: &AssistantPrefs) -> Result<CheckedSettings, Code> {
    let (Some(base_url), Some(model)) = (&preferences.base_url, &preferences.model) else {
        return Err(Code::AssistantNotConfigured);
    };
    let base_url = check_base_url(base_url).map_err(|_| Code::AssistantInvalidUrl)?;
    let model = check_model(model).map_err(|_| Code::AssistantNotConfigured)?;
    Ok(CheckedSettings { base_url, model })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_assistant_settings_are_checked() {
        for (url, expected) in [
            (
                "https://llm.example/v1",
                Ok("https://llm.example/v1".to_string()),
            ),
            ("  https://h/v1/ ", Ok("https://h/v1".to_string())),
            ("HTTPS://h:8443/v1", Ok("https://h:8443/v1".to_string())),
            (
                "http://127.0.0.1:4000/v1",
                Ok("http://127.0.0.1:4000/v1".to_string()),
            ),
            (
                "http://localhost:4000",
                Ok("http://localhost:4000".to_string()),
            ),
            (
                "http://[::1]:4000/v1",
                Ok("http://[::1]:4000/v1".to_string()),
            ),
            (
                "https://[fd00::1]/v1",
                Ok("https://[fd00::1]/v1".to_string()),
            ),
            ("http://llm.example", Err(UrlProblem::PlainHttp)),
            ("https://u:p@h/v1", Err(UrlProblem::UserInfo)),
            ("https://h/v1?k=x", Err(UrlProblem::QueryOrFragment)),
            ("https://h/v1#x", Err(UrlProblem::QueryOrFragment)),
            ("ftp://h", Err(UrlProblem::Scheme)),
            ("llm.example/v1", Err(UrlProblem::Scheme)),
            ("https://h/v 1", Err(UrlProblem::Host)),
            ("https:///v1", Err(UrlProblem::Host)),
            ("https://h:0/v1", Err(UrlProblem::Port)),
            ("https://h:70000/v1", Err(UrlProblem::Port)),
            ("https://h:/v1", Err(UrlProblem::Port)),
            ("", Err(UrlProblem::Empty)),
        ] {
            assert_eq!(check_base_url(url), expected, "{url}");
        }
        let long = format!("https://h/{}", "a".repeat(MAX_URL_CHARS - 9));
        assert_eq!(long.chars().count(), MAX_URL_CHARS + 1);
        assert_eq!(check_base_url(&long), Err(UrlProblem::TooLong));

        assert_eq!(
            check_model(" deepseek-chat "),
            Ok("deepseek-chat".to_string())
        );
        assert_eq!(check_model(""), Err(ModelProblem::Empty));
        assert_eq!(check_model(&"m".repeat(201)), Err(ModelProblem::TooLong));
        assert_eq!(check_model("a\u{7}b"), Err(ModelProblem::BadCharacter));

        assert!(ApiKey::new(" sk-kd-witness ").is_ok());
        assert_eq!(ApiKey::new("  ").err(), Some(KeyProblem::Empty));
        assert_eq!(ApiKey::new("sk kd").err(), Some(KeyProblem::BadCharacter));
        assert_eq!(ApiKey::new("clé").err(), Some(KeyProblem::BadCharacter));
        assert_eq!(
            ApiKey::new(&"k".repeat(MAX_KEY_BYTES + 1)).err(),
            Some(KeyProblem::TooLong)
        );

        let key = ApiKey::new("kd-witness-llm-key").expect("key");
        assert_eq!(format!("{key:?}"), "ApiKey([REDACTED])");
        let store = MemoryKeyStore::default();
        assert!(matches!(store.read(), Ok(None)));
        assert!(store.save(&key).is_ok());
        let read = store.read().ok().flatten().expect("saved key");
        assert_eq!(read.expose(), "kd-witness-llm-key");
        let debug = format!("{store:?} {:?}", store.read());
        assert!(!debug.contains("kd-witness"), "{debug}");
        assert!(store.forget().is_ok());
        assert!(matches!(store.read(), Ok(None)));
        assert_eq!(
            UnavailableKeyStore.save(&key),
            Err(KeyStoreError::Unavailable)
        );

        let prefs = AssistantPrefs {
            base_url: Some("https://llm.example/v1/".to_string()),
            model: Some("deepseek-chat".to_string()),
            key_saved: true,
        };
        assert!(is_configured(&prefs));
        assert!(!is_configured(&AssistantPrefs {
            key_saved: false,
            ..prefs.clone()
        }));
        assert_eq!(
            checked_settings(&AssistantPrefs {
                base_url: Some("http://llm.example/v1".to_string()),
                ..prefs.clone()
            }),
            Err(Code::AssistantInvalidUrl)
        );
        assert_eq!(
            checked_settings(&AssistantPrefs::default()),
            Err(Code::AssistantNotConfigured)
        );
        assert_eq!(
            KeyStoreError::Refused { status: -128 }
                .code()
                .1
                .get(param::STATUS)
                .map(String::as_str),
            Some("-128")
        );

        // The preferences round trip: `[assistant]` written by the toml crate, read back
        // equal, even with a model holding `"` and `\`; never the key.
        let folder = tempfile::tempdir().expect("temporary folder");
        let path = folder.path().join("preferences.toml");
        let preferences = crate::settings::Preferences {
            assistant: AssistantPrefs {
                base_url: Some("https://llm.example.internal/v1".to_string()),
                model: Some(r#"deep"seek\chat"#.to_string()),
                key_saved: true,
            },
            ..crate::settings::Preferences::default()
        };
        crate::settings::save_preferences(&path, &preferences).expect("saved");
        let text = std::fs::read_to_string(&path).expect("read back");
        assert!(text.contains("\n[assistant]\n"), "{text}");
        assert!(text.contains("key_saved = true"), "{text}");
        assert!(!text.contains("kd-witness"), "{text}");
        assert_eq!(crate::settings::load_preferences(&path), preferences);
        crate::settings::save_preferences(&path, &crate::settings::Preferences::default())
            .expect("saved");
        let text = std::fs::read_to_string(&path).expect("read back");
        assert!(
            !text.contains("\n[assistant]"),
            "an empty table is left out: {text}"
        );
        std::fs::write(
            &path,
            "[assistant]\nbase_url = 3\nmodel = \"m\"\nkey_saved = \"yes\"\n",
        )
        .expect("written");
        assert_eq!(
            crate::settings::load_preferences(&path).assistant,
            AssistantPrefs {
                base_url: None,
                model: Some("m".to_string()),
                key_saved: false,
            },
            "a wrong type is ignored alone"
        );
    }

    /// A fake store (in memory) that counts its writes and can refuse them.
    #[derive(Debug, Default)]
    struct Recording {
        store: MemoryKeyStore,
        saves: std::sync::atomic::AtomicUsize,
        refuse: bool,
        refuse_forget: bool,
    }

    impl Recording {
        fn holding(text: &str) -> Recording {
            Recording {
                store: MemoryKeyStore::holding(ApiKey::new(text).expect("key")),
                ..Recording::default()
            }
        }

        fn saves(&self) -> usize {
            self.saves.load(std::sync::atomic::Ordering::SeqCst)
        }

        /// The key held, as text.
        fn held(&self) -> Option<String> {
            let key = self.store.read().expect("memory store");
            key.map(|key| key.expose().to_string())
        }
    }

    impl ApiKeyStore for Recording {
        fn read(&self) -> Result<Option<ApiKey>, KeyStoreError> {
            self.store.read()
        }

        fn save(&self, key: &ApiKey) -> Result<(), KeyStoreError> {
            self.saves.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if self.refuse {
                return Err(KeyStoreError::Refused { status: -128 });
            }
            self.store.save(key)
        }

        fn forget(&self) -> Result<(), KeyStoreError> {
            if self.refuse_forget {
                return Err(KeyStoreError::Refused { status: -128 });
            }
            self.store.forget()
        }
    }

    /// The text of `store.read()`.
    fn read_text(store: &dyn ApiKeyStore) -> Option<String> {
        let key = store.read().expect("read");
        key.map(|key| key.expose().to_string())
    }

    struct Captured(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for Captured {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            lock(&self.0).extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// The log lines written on this thread while `work` runs, at every level.
    fn logged(work: impl FnOnce()) -> String {
        let buffer = Arc::new(Mutex::new(Vec::new()));
        let writer = Arc::clone(&buffer);
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_ansi(false)
            .with_writer(move || Captured(Arc::clone(&writer)))
            .finish();
        tracing::subscriber::with_default(subscriber, work);
        String::from_utf8_lossy(&lock(&buffer)).into_owned()
    }

    #[test]
    fn a_key_only_under_the_old_name_is_copied_and_the_old_item_kept() {
        let new = Arc::new(Recording::default());
        let old = Arc::new(Recording::holding("kd-witness-old-key"));
        let store = MovedKeyStore::new(new.clone(), old.clone());
        let logs = logged(|| {
            assert_eq!(read_text(&store).as_deref(), Some("kd-witness-old-key"));
        });
        assert_eq!(new.held().as_deref(), Some("kd-witness-old-key"));
        assert_eq!(new.saves(), 1);
        assert_eq!(old.held().as_deref(), Some("kd-witness-old-key"));
        assert_eq!(old.saves(), 0);
        assert!(logs.contains("assistant key copied"), "{logs}");
        assert!(!logs.contains("kd-witness"), "{logs}");
        // The next read finds the copy: nothing is written again.
        assert_eq!(read_text(&store).as_deref(), Some("kd-witness-old-key"));
        assert_eq!(new.saves(), 1);
        // Saving changes the new item only.
        assert!(
            store
                .save(&ApiKey::new("kd-witness-typed").expect("key"))
                .is_ok()
        );
        assert_eq!(new.held().as_deref(), Some("kd-witness-typed"));
        assert_eq!(old.held().as_deref(), Some("kd-witness-old-key"));
        assert_eq!(old.saves(), 0);
        let debug = format!("{store:?}");
        assert!(!debug.contains("kd-witness"), "{debug}");
        // Forgetting deletes both items.
        assert!(store.forget().is_ok());
        assert_eq!(new.held(), None);
        assert_eq!(old.held(), None);
    }

    #[test]
    fn a_forgotten_key_is_never_copied_back_from_the_old_item() {
        let new = Arc::new(Recording::default());
        let old = Arc::new(Recording::holding("kd-witness-old-key"));
        let store = MovedKeyStore::new(new.clone(), old.clone());
        assert_eq!(read_text(&store).as_deref(), Some("kd-witness-old-key"));
        assert_eq!(new.saves(), 1);

        assert!(store.forget().is_ok());
        assert_eq!(new.held(), None);
        assert_eq!(old.held(), None);
        // A later read finds no key under either name and writes nothing.
        assert_eq!(read_text(&store), None);
        assert_eq!(new.saves(), 1);
        assert_eq!(old.saves(), 0);
    }

    #[test]
    fn a_refused_forget_of_the_old_item_keeps_the_new_key() {
        let new = Arc::new(Recording::holding("kd-witness-new-key"));
        let old = Arc::new(Recording {
            refuse_forget: true,
            ..Recording::holding("kd-witness-old-key")
        });
        let store = MovedKeyStore::new(new.clone(), old.clone());
        assert_eq!(store.forget(), Err(KeyStoreError::Refused { status: -128 }));
        // Nothing changed: the old key is never the only copy left.
        assert_eq!(new.held().as_deref(), Some("kd-witness-new-key"));
        assert_eq!(old.held().as_deref(), Some("kd-witness-old-key"));
    }

    #[test]
    fn the_new_key_wins_over_the_old_one_and_nothing_is_written() {
        let new = Arc::new(Recording::holding("kd-witness-new-key"));
        let old = Arc::new(Recording::holding("kd-witness-old-key"));
        let store = MovedKeyStore::new(new.clone(), old.clone());
        assert_eq!(read_text(&store).as_deref(), Some("kd-witness-new-key"));
        assert_eq!(new.saves(), 0);
        assert_eq!(old.saves(), 0);
        assert_eq!(old.held().as_deref(), Some("kd-witness-old-key"));
    }

    #[test]
    fn no_key_under_either_name_is_not_found_and_nothing_is_written() {
        let new = Arc::new(Recording::default());
        let old = Arc::new(Recording::default());
        let store = MovedKeyStore::new(new.clone(), old.clone());
        assert_eq!(read_text(&store), None);
        assert_eq!(new.saves(), 0);
        assert_eq!(old.saves(), 0);
        assert_eq!(new.held(), None);
    }

    #[test]
    fn a_copy_that_fails_still_returns_the_key_and_logs_no_secret() {
        let new = Arc::new(Recording {
            refuse: true,
            ..Recording::default()
        });
        let old = Arc::new(Recording::holding("kd-witness-old-key"));
        let store = MovedKeyStore::new(new.clone(), old.clone());
        let logs = logged(|| {
            assert_eq!(read_text(&store).as_deref(), Some("kd-witness-old-key"));
        });
        assert_eq!(new.saves(), 1);
        assert_eq!(new.held(), None);
        assert_eq!(old.held().as_deref(), Some("kd-witness-old-key"));
        assert!(logs.contains("assistant key not copied"), "{logs}");
        assert!(logs.contains("status -128"), "{logs}");
        assert!(!logs.contains("kd-witness"), "{logs}");
        // The next read tries the copy again and still answers.
        assert_eq!(read_text(&store).as_deref(), Some("kd-witness-old-key"));
        assert_eq!(new.saves(), 2);
    }

    #[test]
    fn the_keychain_services_are_the_new_and_the_old_name() {
        assert_eq!(KEYCHAIN_SERVICE, "kubetaro");
        assert_eq!(OLD_KEYCHAIN_SERVICE, crate::migration::OLD_APP_DIR_NAME);
        assert_eq!(KEYCHAIN_ACCOUNT, "assistant-api-key");
    }
}
