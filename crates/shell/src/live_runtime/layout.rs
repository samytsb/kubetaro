//! Where the live host keeps its store files and what it remembers between sessions (one
//! SQLite file per partition, one sub-partition per confirmed identity, the app opens the
//! most recent one).
//!
//! ```text
//! <cache>/partitions/<partition key>/<sub>.sqlite   one store per confirmed identity
//! <cache>/partitions/<partition key>/latest         the sub-partition opened last
//! <data>/contexts/<context tag>.env                 the environment fingerprint saved
//!                                                    by the previous session
//! <data>/contexts/<context tag>.forwards.toml       the port-forwards used before
//!                                                    ([`crate::port_forward`])
//! ```
//!
//! `<sub>` is the HMAC of the confirmed identity (64 hex characters), or
//! [`UNCONFIRMED_SUB`] while SelfSubjectReview is not served. Context names never
//! appear in file names (an EKS ARN holds `/` and `:`): `<context tag>` is an HMAC of
//! the name with the installation key.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use kd_api::UnixMillis;
use kd_core::identity::{EnvFingerprint, PartitionKey};

use crate::settings::AppDirs;

/// The sub-partition of data whose identity could not be confirmed.
pub(crate) const UNCONFIRMED_SUB: &str = "unconfirmed";

/// The paths of the store partitions and of the saved fingerprints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StoreLayout {
    partitions: PathBuf,
    contexts: PathBuf,
}

impl StoreLayout {
    /// The layout inside the app folders.
    pub(crate) fn new(dirs: &AppDirs) -> Self {
        StoreLayout {
            partitions: dirs.cache.join("partitions"),
            contexts: dirs.data.join("contexts"),
        }
    }

    /// The folder of a partition.
    fn partition_dir(&self, partition: &PartitionKey) -> Option<PathBuf> {
        is_hex_name(&partition.0).then(|| self.partitions.join(&partition.0))
    }

    /// The store file of the sub-partition `sub` of `partition`.
    pub(crate) fn store_file(&self, partition: &PartitionKey, sub: &str) -> Option<PathBuf> {
        if !is_sub_name(sub) {
            return None;
        }
        Some(self.partition_dir(partition)?.join(format!("{sub}.sqlite")))
    }

    /// The sub-partition of `partition` opened last, if any (and still valid).
    pub(crate) fn latest_sub(&self, partition: &PartitionKey) -> Option<String> {
        let marker = self.partition_dir(partition)?.join("latest");
        let text = fs::read_to_string(marker).ok()?;
        let sub = text.trim();
        is_sub_name(sub).then(|| sub.to_string())
    }

    /// Records `sub` as the sub-partition of `partition` to open next time, creating
    /// the folder (0700 on Unix).
    pub(crate) fn set_latest_sub(&self, partition: &PartitionKey, sub: &str) -> io::Result<()> {
        let Some(dir) = self.partition_dir(partition) else {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        };
        if !is_sub_name(sub) {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        }
        create_private_dir(&dir)?;
        write_atomically(&dir.join("latest"), sub.as_bytes())
    }

    /// The store file to open at startup for `partition`: its latest sub-partition,
    /// when its file exists.
    pub(crate) fn startup_store(&self, partition: &PartitionKey) -> Option<(String, PathBuf)> {
        let sub = self.latest_sub(partition)?;
        let file = self.store_file(partition, &sub)?;
        file.is_file().then_some((sub, file))
    }

    /// When the latest store of `partition` was last written (whether a cache exists;
    /// the "last opened" of the picker is [`StoreLayout::opened_at`]).
    pub(crate) fn cached_at(&self, partition: &PartitionKey) -> Option<UnixMillis> {
        let (_, file) = self.startup_store(partition)?;
        // The WAL file is written more often than the main file.
        let mut wal = file.clone().into_os_string();
        wal.push("-wal");
        [PathBuf::from(wal), file]
            .iter()
            .filter_map(|path| fs::metadata(path).ok()?.modified().ok())
            .max()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
    }

    /// When the context tagged `tag` was last opened: the time its fingerprint was
    /// saved, at the start of each of its sessions. A partition is shared by every
    /// context on the same cluster and user (an EKS ARN and its alias): its store time
    /// would date the open of one by the session of the other.
    pub(crate) fn opened_at(&self, tag: &str) -> Option<UnixMillis> {
        if !is_hex_name(tag) {
            return None;
        }
        let modified = fs::metadata(self.contexts.join(format!("{tag}.env")))
            .ok()?
            .modified()
            .ok()?;
        let elapsed = modified.duration_since(std::time::UNIX_EPOCH).ok()?;
        i64::try_from(elapsed.as_millis()).ok()
    }

    /// The file of the port-forwards used before in the context tagged `tag`.
    pub(crate) fn forwards_file(&self, tag: &str) -> Option<PathBuf> {
        is_hex_name(tag).then(|| self.contexts.join(format!("{tag}.forwards.toml")))
    }

    /// The fingerprint saved by the previous session of the context tagged `tag`.
    pub(crate) fn saved_fingerprint(&self, tag: &str) -> Option<EnvFingerprint> {
        if !is_hex_name(tag) {
            return None;
        }
        let text = fs::read_to_string(self.contexts.join(format!("{tag}.env"))).ok()?;
        let fingerprint = text.trim();
        is_hex_name(fingerprint).then(|| EnvFingerprint(fingerprint.to_string()))
    }

    /// Saves the fingerprint of the context tagged `tag` for the next session.
    pub(crate) fn save_fingerprint(
        &self,
        tag: &str,
        fingerprint: &EnvFingerprint,
    ) -> io::Result<()> {
        if !is_hex_name(tag) || !is_hex_name(&fingerprint.0) {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        }
        create_private_dir(&self.contexts)?;
        write_atomically(
            &self.contexts.join(format!("{tag}.env")),
            fingerprint.0.as_bytes(),
        )
    }
}

/// 64 lower-case hex characters (an HMAC): safe as a file name.
pub(super) fn is_hex_name(name: &str) -> bool {
    name.len() == 64
        && name
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// A sub-partition name: an HMAC or [`UNCONFIRMED_SUB`].
pub(super) fn is_sub_name(name: &str) -> bool {
    name == UNCONFIRMED_SUB || is_hex_name(name)
}

/// Creates `dir` and its parents; the folders created get mode 0700 on Unix.
fn create_private_dir(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(dir)
    }
}

/// Writes `bytes` to a temporary file next to `path`, then renames it over `path`.
fn write_atomically(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".tmp");
    let temporary = PathBuf::from(temporary);
    fs::write(&temporary, bytes)?;
    fs::rename(&temporary, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(root: &Path) -> StoreLayout {
        StoreLayout {
            partitions: root.join("cache/partitions"),
            contexts: root.join("data/contexts"),
        }
    }

    #[test]
    fn the_latest_sub_partition_is_remembered() {
        let dir = tempfile::tempdir().unwrap();
        let layout = layout(dir.path());
        let partition = PartitionKey("a".repeat(64));
        assert_eq!(layout.latest_sub(&partition), None);
        layout.set_latest_sub(&partition, UNCONFIRMED_SUB).unwrap();
        assert_eq!(
            layout.latest_sub(&partition).as_deref(),
            Some(UNCONFIRMED_SUB)
        );
        // No store file yet: nothing to open at startup.
        assert_eq!(layout.startup_store(&partition), None);
        let file = layout.store_file(&partition, UNCONFIRMED_SUB).unwrap();
        fs::write(&file, b"").unwrap();
        assert_eq!(
            layout.startup_store(&partition),
            Some((UNCONFIRMED_SUB.to_string(), file))
        );
        assert!(layout.cached_at(&partition).is_some());
    }

    #[test]
    fn names_from_files_never_leave_the_folders() {
        let dir = tempfile::tempdir().unwrap();
        let layout = layout(dir.path());
        assert_eq!(
            layout.store_file(&PartitionKey("../x".to_string()), "u"),
            None
        );
        let partition = PartitionKey("b".repeat(64));
        assert_eq!(layout.store_file(&partition, "../../etc"), None);
        let marker_dir = dir.path().join("cache/partitions").join("b".repeat(64));
        fs::create_dir_all(&marker_dir).unwrap();
        fs::write(marker_dir.join("latest"), "../../escape").unwrap();
        assert_eq!(layout.latest_sub(&partition), None);
        assert_eq!(layout.forwards_file("../../settings"), None);
        assert_ne!(
            layout.forwards_file(&"a".repeat(64)),
            layout.forwards_file(&"b".repeat(64))
        );
    }

    #[test]
    fn fingerprints_are_saved_per_context_tag() {
        let dir = tempfile::tempdir().unwrap();
        let layout = layout(dir.path());
        let tag = "c".repeat(64);
        assert_eq!(layout.saved_fingerprint(&tag), None);
        let fingerprint = EnvFingerprint("d".repeat(64));
        layout.save_fingerprint(&tag, &fingerprint).unwrap();
        assert_eq!(layout.saved_fingerprint(&tag), Some(fingerprint));
        assert!(
            layout
                .save_fingerprint("not-hex", &EnvFingerprint("d".repeat(64)))
                .is_err()
        );
    }
}
