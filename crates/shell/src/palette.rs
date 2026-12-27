//! The flat index of the command palette (⌘K): one entry per object the host already
//! holds, for the UI to match on its own thread.
//!
//! # What is in it
//!
//! The objects of the engine (Pods, ExternalSecrets, SecretStores and
//! ClusterSecretStores, the Secrets it watches), the rows of the tables the generic
//! browser holds right now (cert-manager Certificates, any kind whose table was opened and
//! still runs), and the Deployments and the Argo CD Applications of the last periodic
//! reading, by name only while their table is not watched. Each entry is a key (kind,
//! namespace, name), a short state as the cluster writes it (`CrashLoopBackOff`,
//! `SecretSyncedError`, `Degraded`), its severity (the tone), and the name lowercased for
//! matching ([`match_key`]).
//!
//! # Rules
//!
//! - Building the index reads memory only: it never sends a request, never starts a
//!   watch or a LIST (rule S1/ENG-24: no cluster-wide Secret list or watch ever comes
//!   from it). Only the Secrets the app already watches are in it, by kind, namespace and
//!   name: their state is always empty, no key name nor value is ever read.
//! - The host builds the index on its engine thread while the UI wants it
//!   ([`PaletteCell::set_wanted`], set while the palette is open), when what it holds
//!   changed, at most every [`REFRESH_MS`] (and at least every [`MAX_AGE_MS`]); the
//!   first build after the UI asks comes at the next tick. The UI reads it with
//!   [`PaletteCell::load`], lock-free for the engine (the lock only swaps an `Arc`).
//! - Plain data: no kd-core type (test `public_api`).

#[cfg(any(test, feature = "testkit"))]
use std::sync::atomic::AtomicU64;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use kd_api::ObjectKey;
use kd_api::rows::Severity;

/// How often the index is built again at most while the UI wants it and the data
/// changes, in milliseconds.
pub const REFRESH_MS: i64 = 500;

/// How old the index may get while the UI wants it, in milliseconds: it is built again
/// even when nothing the host can see changed (a SecretStore condition).
pub const MAX_AGE_MS: i64 = 5_000;

/// One object of the index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteEntry {
    /// Kind, namespace and name.
    pub key: ObjectKey,
    /// The state as the cluster writes it (`Running`, `SecretSyncedError`, `2/3`), empty
    /// when there is none to show (a Secret: never anything but its name).
    pub state: String,
    /// The severity of the object: the tone of its state, and the tie-break of the
    /// matcher (failing first).
    pub severity: Severity,
    /// The name, lowercased char by char ([`match_key`]): as many chars as the name.
    pub match_key: String,
}

impl PaletteEntry {
    /// An entry of `key` with its state and severity.
    pub fn new(key: ObjectKey, state: String, severity: Severity) -> PaletteEntry {
        let match_key = match_key(&key.name);
        PaletteEntry {
            key,
            state,
            severity,
            match_key,
        }
    }
}

/// The index at one moment.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PaletteIndex {
    /// Increases with each build (0: never built).
    pub revision: u64,
    /// The entries, engine objects first (in key order), then the rows of the generic
    /// tables; one entry per key.
    pub entries: Vec<PaletteEntry>,
}

/// The name lowercased one char at a time, each char replaced by the first char of its
/// lowercase form, without its accent: the key has exactly as many chars as the name, so
/// that a match found in the key highlights the same chars of the name (UTF-8 safe).
pub fn match_key(name: &str) -> String {
    name.chars()
        .map(|letter| without_accent(letter.to_lowercase().next().unwrap_or(letter)))
        .collect()
}

/// The lowercase `letter` without its accent, for the letters of the languages of the app.
fn without_accent(letter: char) -> char {
    match letter {
        'à' | 'á' | 'â' | 'ã' | 'ä' => 'a',
        'ç' => 'c',
        'è' | 'é' | 'ê' | 'ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' => 'i',
        'ñ' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' => 'o',
        'ù' | 'ú' | 'û' | 'ü' => 'u',
        'ÿ' => 'y',
        _ => letter,
    }
}

/// The shared cell of the index: the engine thread publishes, the UI loads. Cloning it
/// shares it.
#[derive(Debug, Clone)]
pub struct PaletteCell {
    shared: Arc<Shared>,
}

#[derive(Debug)]
struct Shared {
    current: Mutex<Arc<PaletteIndex>>,
    wanted: AtomicBool,
    /// How many times the index was built (tests only).
    #[cfg(any(test, feature = "testkit"))]
    builds: AtomicU64,
}

impl Default for PaletteCell {
    fn default() -> Self {
        PaletteCell::new()
    }
}

impl PaletteCell {
    /// A cell that holds an empty index, not wanted.
    pub fn new() -> PaletteCell {
        PaletteCell {
            shared: Arc::new(Shared {
                current: Mutex::new(Arc::new(PaletteIndex::default())),
                wanted: AtomicBool::new(false),
                #[cfg(any(test, feature = "testkit"))]
                builds: AtomicU64::new(0),
            }),
        }
    }

    /// A cell that holds `index` (tests).
    #[cfg(any(test, feature = "testkit"))]
    pub fn with_index(index: PaletteIndex) -> PaletteCell {
        let cell = PaletteCell::new();
        cell.publish(index);
        cell
    }

    /// The latest index.
    pub fn load(&self) -> Arc<PaletteIndex> {
        match self.shared.current.lock() {
            Ok(current) => Arc::clone(&current),
            Err(poisoned) => Arc::clone(&poisoned.into_inner()),
        }
    }

    /// The UI wants the index kept up to date (the palette is open), or not any more.
    /// Nothing is sent anywhere: the engine thread reads the flag at its next tick.
    pub fn set_wanted(&self, wanted: bool) {
        self.shared.wanted.store(wanted, Ordering::Relaxed);
    }

    /// Whether the UI wants the index.
    pub fn wanted(&self) -> bool {
        self.shared.wanted.load(Ordering::Relaxed)
    }

    /// How many times the index was built (tests).
    #[cfg(any(test, feature = "testkit"))]
    pub fn builds(&self) -> u64 {
        self.shared.builds.load(Ordering::Relaxed)
    }

    /// Replaces the index (host side).
    pub(crate) fn publish(&self, index: PaletteIndex) {
        let index = Arc::new(index);
        match self.shared.current.lock() {
            Ok(mut current) => *current = index,
            Err(poisoned) => *poisoned.into_inner() = index,
        }
        #[cfg(any(test, feature = "testkit"))]
        self.shared.builds.fetch_add(1, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kd_api::Kind;

    #[test]
    fn the_match_key_keeps_one_char_per_char_of_the_name() {
        for name in ["db-Credentials", "Ünïcode-ÉTÉ", "İstanbul-ß", "日本-API"] {
            let key = match_key(name);
            assert_eq!(key.chars().count(), name.chars().count(), "{name}");
        }
        assert_eq!(match_key("DB-Cred"), "db-cred");
        assert_eq!(match_key("ÉTÉ"), "ete");
    }

    #[test]
    fn the_match_key_has_no_accent_of_the_five_languages() {
        for (name, key) in [
            ("Problèmes", "problemes"),
            ("Événements", "evenements"),
            ("Réseau, Où, Île, Ça", "reseau, ou, ile, ca"),
            ("Diagnóstico, Año, Menú", "diagnostico, ano, menu"),
            ("Übersicht, Größe, Zähler", "ubersicht, große, zahler"),
            ("Visão, Ações, Português", "visao, acoes, portugues"),
        ] {
            assert_eq!(match_key(name), key);
        }
    }

    #[test]
    fn the_cell_publishes_and_says_whether_it_is_wanted() {
        let cell = PaletteCell::new();
        let reader = cell.clone();
        assert!(!reader.wanted());
        assert_eq!(reader.load().revision, 0);
        reader.set_wanted(true);
        assert!(cell.wanted());
        cell.publish(PaletteIndex {
            revision: 1,
            entries: vec![PaletteEntry::new(
                ObjectKey::namespaced(Kind::Pod, "web", "API-0"),
                "Running".to_string(),
                Severity::Healthy,
            )],
        });
        let index = reader.load();
        assert_eq!(index.revision, 1);
        assert_eq!(index.entries[0].match_key, "api-0");
        assert_eq!(reader.builds(), 1);
    }
}
