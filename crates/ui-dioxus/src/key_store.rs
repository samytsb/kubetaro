//! The safe place of the system for the API key of the assistant.
//!
//! - macOS: the Keychain, in kd-shell ([`kd_shell::assistant::system_key_store`]).
//! - Linux: the keyring of the desktop (`linux.rs` speaks to it, `keyring.rs` holds the
//!   steps, tested on every system).
//! - Windows: the Credential Manager (`windows.rs`).
//!
//! The stores of Linux and Windows are here because this crate already has their
//! libraries. All of them block, and may wait for the user: never call them on the UI
//! thread. Only this folder reads the text of the key (a test checks it).

use std::sync::Arc;

use kd_shell::ApiKeyStore;

#[cfg(any(target_os = "linux", test))]
mod keyring;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

/// The key store of the app on this system: asked once per run, with the choice to keep a
/// key in memory until the app quits. Nothing is read before the first question.
pub fn system() -> Arc<dyn ApiKeyStore> {
    #[cfg(target_os = "linux")]
    let store = app_store(linux::KeyringStore);
    #[cfg(windows)]
    let store = app_store(windows::CredentialManagerStore::default());
    #[cfg(not(any(target_os = "linux", windows)))]
    let store = kd_shell::assistant::system_key_store();
    store
}

#[cfg(any(target_os = "linux", windows))]
fn app_store(system: impl ApiKeyStore) -> Arc<dyn ApiKeyStore> {
    Arc::new(kd_shell::app_key_store::AppKeyStore::new(Arc::new(system)))
}
