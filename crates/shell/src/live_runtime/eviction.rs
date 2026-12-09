//! Eviction of the store partitions, once per process, [`EVICTION_DELAY`] after the first
//! live host started:
//! - corrupt copies (`<sub>.sqlite.corrupt-<time>`, and their `-wal` and `-shm`) expire
//!   after [`CORRUPT_COPY_MS`] (7 days);
//! - a partition unused for [`UNUSED_PARTITION_MS`] (30 days) is deleted: its folder,
//!   with every sub-partition. "Used" is the newest modification time of its files;
//! - the caches quarantined after a core panic (`<cache>/quarantine/partitions-<time>`,
//!   moved by `app_startup::quarantine_partitions`) expire after 7 days too;
//! - above [`MAX_TOTAL_BYTES`] (2 GB) for the partitions and the quarantine together,
//!   the quarantined caches go first (oldest first), then the oldest journal entries of
//!   the other partitions, a batch at a time, oldest first, until the total fits.
//!   Snapshots are never deleted, so the total may stay above the cap. The partition in
//!   use keeps its own 500 MB cap (the engine's purge).
//!
//! The partition of a running engine is never touched: the live host holds a
//! [`PartitionClaim`] for it. Each deletion or trim holds the registry lock, so an engine
//! that moves to a partition waits for the operation to end before it opens its store.
//!
//! Only names the store layout writes are touched: a partition folder is 64 lower-case
//! hex characters, a store file is `<sub>.sqlite`. Symbolic links are never followed.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use kd_api::UnixMillis;
use kd_core::store::SnapshotStore;

use super::layout::{is_hex_name, is_sub_name};
use crate::app_startup::{PARTITIONS_DIR, QUARANTINE_DIR};

/// One day.
const DAY_MS: i64 = 24 * 60 * 60 * 1_000;

/// A partition unused for this long is deleted.
pub(crate) const UNUSED_PARTITION_MS: i64 = 30 * DAY_MS;

/// A corrupt copy or a quarantined cache older than this is deleted (it was kept for
/// the diagnostic report).
pub(crate) const CORRUPT_COPY_MS: i64 = 7 * DAY_MS;

/// Largest total size of the partitions before journal entries are deleted: 2 GB.
pub(crate) const MAX_TOTAL_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// Journal entries deleted from one file by one trim.
pub(crate) const TRIM_BATCH_ROWS: u32 = 10_000;

/// Time between the start of the first live host and the eviction: never during the
/// first display and the first lists.
const EVICTION_DELAY: Duration = Duration::from_secs(120);

/// Trims of one eviction at most (a guard: 10⁹ entries).
const MAX_TRIMS: usize = 100_000;

/// The partition folders in use, with the number of claims of each.
static IN_USE: Mutex<BTreeMap<PathBuf, usize>> = Mutex::new(BTreeMap::new());

/// Whether the eviction of this process is already scheduled.
static SCHEDULED: AtomicBool = AtomicBool::new(false);

/// The partition folder of a running engine: the eviction leaves it alone until the
/// claim is dropped.
#[derive(Debug)]
pub(crate) struct PartitionClaim {
    folder: PathBuf,
}

/// Claims the partition folder of `store` (the folder of the file). Waits while the
/// eviction works on it. `None` without a store.
pub(crate) fn claim(store: Option<&Path>) -> Option<PartitionClaim> {
    let folder = store?.parent()?.to_path_buf();
    *registry().entry(folder.clone()).or_insert(0) += 1;
    Some(PartitionClaim { folder })
}

impl Drop for PartitionClaim {
    fn drop(&mut self) {
        let mut in_use = registry();
        if let Some(count) = in_use.get_mut(&self.folder) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                in_use.remove(&self.folder);
            }
        }
    }
}

fn registry() -> MutexGuard<'static, BTreeMap<PathBuf, usize>> {
    IN_USE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Runs `operation` on `folder` while holding the registry lock, unless the folder is
/// claimed.
fn unless_claimed<T>(folder: &Path, operation: impl FnOnce() -> Option<T>) -> Option<T> {
    let in_use = registry();
    if in_use.contains_key(folder) {
        return None;
    }
    let result = operation();
    drop(in_use);
    result
}

/// The limits of an eviction; the app uses [`EvictionLimits::default`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EvictionLimits {
    pub(crate) unused_ms: i64,
    pub(crate) corrupt_copy_ms: i64,
    pub(crate) max_total_bytes: u64,
    pub(crate) trim_rows: u32,
}

impl Default for EvictionLimits {
    fn default() -> Self {
        EvictionLimits {
            unused_ms: UNUSED_PARTITION_MS,
            corrupt_copy_ms: CORRUPT_COPY_MS,
            max_total_bytes: MAX_TOTAL_BYTES,
            trim_rows: TRIM_BATCH_ROWS,
        }
    }
}

/// What an eviction did (counts only, for the log).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct EvictionReport {
    pub(crate) copies_removed: usize,
    pub(crate) quarantines_removed: usize,
    pub(crate) partitions_removed: usize,
    pub(crate) journal_entries_removed: u64,
    /// Total size of the partitions after the eviction.
    pub(crate) total_bytes: u64,
}

/// Starts the eviction of the cache folder `cache` on its own thread, [`EVICTION_DELAY`]
/// from now; later calls in the same process do nothing.
pub(crate) fn schedule_once(cache: PathBuf) {
    if SCHEDULED.swap(true, Ordering::SeqCst) {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("kd-evict".to_string())
        .spawn(move || {
            std::thread::sleep(EVICTION_DELAY);
            let now = crate::clock::system_now();
            let report = evict(&cache, now, &EvictionLimits::default());
            tracing::info!(
                copies = report.copies_removed,
                quarantines = report.quarantines_removed,
                partitions = report.partitions_removed,
                journal_entries = report.journal_entries_removed,
                total_bytes = report.total_bytes,
                "store eviction"
            );
        });
    if spawned.is_err() {
        tracing::warn!("the store eviction thread did not start");
    }
}

/// Evicts what is due at `now` in the cache folder `cache` (its `partitions` and
/// `quarantine` folders; see the module documentation).
pub(crate) fn evict(cache: &Path, now: UnixMillis, limits: &EvictionLimits) -> EvictionReport {
    let partitions = cache.join(PARTITIONS_DIR);
    let mut report = EvictionReport::default();
    for folder in partition_folders(&partitions) {
        report.copies_removed += remove_expired_copies(&folder, now, limits.corrupt_copy_ms);
        let unused = last_use(&folder).is_some_and(|at| now - at > limits.unused_ms);
        if unused && remove_partition(&folder) {
            report.partitions_removed += 1;
        }
    }
    for (made_at, folder) in quarantined(cache) {
        let expired = now - made_at > limits.corrupt_copy_ms;
        if expired && fs::remove_dir_all(&folder).is_ok() {
            report.quarantines_removed += 1;
        }
    }
    // Above the cap, the quarantined caches go before any journal entry, oldest first.
    for (_, folder) in quarantined(cache) {
        if total_bytes(cache) <= limits.max_total_bytes {
            break;
        }
        if fs::remove_dir_all(&folder).is_ok() {
            report.quarantines_removed += 1;
        }
    }
    report.journal_entries_removed = trim_to_cap(cache, limits);
    report.total_bytes = total_bytes(cache);
    report
}

/// The caches quarantined after a core panic, oldest first: real folders
/// `<cache>/quarantine/partitions-<time>` (or `-<time>-<n>`), never links.
fn quarantined(cache: &Path) -> Vec<(UnixMillis, PathBuf)> {
    let Ok(entries) = fs::read_dir(cache.join(QUARANTINE_DIR)) else {
        return Vec::new();
    };
    let mut folders: Vec<(UnixMillis, PathBuf)> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| {
            let made_at = entry.file_name().to_str().and_then(quarantine_time)?;
            Some((made_at, entry.path()))
        })
        .collect();
    folders.sort();
    folders
}

/// The time in the name of a quarantined cache: `partitions-<time>`, or
/// `partitions-<time>-<n>` when that name was taken.
fn quarantine_time(name: &str) -> Option<UnixMillis> {
    let rest = name.strip_prefix(PARTITIONS_DIR)?.strip_prefix('-')?;
    let (time, number) = match rest.split_once('-') {
        Some((time, number)) => (time, Some(number)),
        None => (rest, None),
    };
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    if !digits(time) || number.is_some_and(|number| !digits(number)) {
        return None;
    }
    time.parse().ok()
}

/// Size of the regular files under `folder`, `depth` levels down at most, never
/// through a link.
fn tree_bytes(folder: &Path, depth: usize) -> u64 {
    let Ok(entries) = fs::read_dir(folder) else {
        return 0;
    };
    entries
        .filter_map(Result::ok)
        .map(|entry| match entry.file_type() {
            Ok(kind) if kind.is_file() => entry.metadata().map_or(0, |metadata| metadata.len()),
            Ok(kind) if kind.is_dir() && depth > 0 => tree_bytes(&entry.path(), depth - 1),
            _ => 0,
        })
        .sum()
}

/// The partition folders (real folders with a partition name, never links).
fn partition_folders(partitions: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(partitions) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_str().is_some_and(is_hex_name))
        // `file_type` does not follow a link.
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .collect()
}

/// The regular files of `folder` (never through a link), with their size and
/// modification time.
fn files(folder: &Path) -> Vec<(PathBuf, u64, Option<SystemTime>)> {
    let Ok(entries) = fs::read_dir(folder) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            // On Unix, `DirEntry::metadata` does not follow a link.
            let metadata = entry.metadata().ok()?;
            metadata
                .is_file()
                .then(|| (entry.path(), metadata.len(), metadata.modified().ok()))
        })
        .collect()
}

fn millis(time: SystemTime) -> Option<UnixMillis> {
    let elapsed = time.duration_since(UNIX_EPOCH).ok()?;
    i64::try_from(elapsed.as_millis()).ok()
}

/// When the partition was last used: the newest modification time of its files, or of
/// the folder when it has none. `None` when no time can be read (never deleted).
fn last_use(folder: &Path) -> Option<UnixMillis> {
    let newest_file = files(folder)
        .iter()
        .filter_map(|(_, _, modified)| millis((*modified)?))
        .max();
    newest_file.or_else(|| millis(fs::symlink_metadata(folder).ok()?.modified().ok()?))
}

/// Deletes the corrupt copies of `folder` older than `max_age`. Returns how many files
/// were deleted.
fn remove_expired_copies(folder: &Path, now: UnixMillis, max_age: i64) -> usize {
    files(folder)
        .into_iter()
        .filter(|(path, _, _)| {
            let made_at = path
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(copy_time);
            made_at.is_some_and(|at| now - at > max_age)
        })
        .filter(|(path, _, _)| fs::remove_file(path).is_ok())
        .count()
}

/// The time in the name of a corrupt copy: `<sub>.sqlite.corrupt-<time>`, followed by
/// `-wal` or `-shm` for its sidecar files.
fn copy_time(name: &str) -> Option<UnixMillis> {
    let (sub, rest) = name.split_once(".sqlite.corrupt-")?;
    if !is_sub_name(sub) {
        return None;
    }
    let digits = rest
        .strip_suffix("-wal")
        .or_else(|| rest.strip_suffix("-shm"))
        .unwrap_or(rest);
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// Deletes an unused partition folder, unless it is claimed. Returns whether it was
/// deleted.
fn remove_partition(folder: &Path) -> bool {
    // `remove_dir_all` deletes a link, never what it points to.
    unless_claimed(folder, || fs::remove_dir_all(folder).ok()).is_some()
}

/// Total size of the regular files of every partition folder and of the quarantined
/// caches (`quarantine/partitions-<time>/<partition>/<file>`).
fn total_bytes(cache: &Path) -> u64 {
    let partitions: u64 = partition_folders(&cache.join(PARTITIONS_DIR))
        .iter()
        .flat_map(|folder| files(folder))
        .map(|(_, size, _)| size)
        .sum();
    let quarantine: u64 = quarantined(cache)
        .iter()
        .map(|(_, folder)| tree_bytes(folder, 1))
        .sum();
    partitions + quarantine
}

/// The store files of `folder`: `<sub>.sqlite`, not empty.
fn store_files(folder: &Path) -> Vec<PathBuf> {
    files(folder)
        .into_iter()
        .filter(|(path, size, _)| {
            *size > 0
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .and_then(|name| name.strip_suffix(".sqlite"))
                    .is_some_and(is_sub_name)
        })
        .map(|(path, _, _)| path)
        .collect()
}

/// Deletes the oldest journal entries of the unclaimed partitions while the total is
/// above the cap. Returns how many entries were deleted.
fn trim_to_cap(cache: &Path, limits: &EvictionLimits) -> u64 {
    if total_bytes(cache) <= limits.max_total_bytes {
        return 0;
    }
    // The date of the oldest entry of each store file that has one.
    let mut oldest: BTreeMap<PathBuf, UnixMillis> = BTreeMap::new();
    for folder in partition_folders(&cache.join(PARTITIONS_DIR)) {
        for file in store_files(&folder) {
            if let Some(at) = with_store(&file, |store| store.oldest_journal_at().ok()?) {
                oldest.insert(file, at);
            }
        }
    }
    let mut skipped = BTreeSet::new();
    let mut removed = 0;
    for _ in 0..MAX_TRIMS {
        if total_bytes(cache) <= limits.max_total_bytes {
            break;
        }
        let Some(file) = oldest
            .iter()
            .filter(|(file, _)| !skipped.contains(*file))
            .min_by_key(|(_, at)| **at)
            .map(|(file, _)| file.clone())
        else {
            break;
        };
        let trimmed = with_store(&file, |store| {
            let deleted = store.trim_oldest_journal(limits.trim_rows).ok()?;
            store.release_free_pages(None).ok()?;
            store.checkpoint().ok()?;
            Some((deleted, store.oldest_journal_at().ok()?))
        });
        match trimmed {
            Some((deleted, next)) if deleted > 0 => {
                removed += deleted;
                match next {
                    Some(at) => oldest.insert(file, at),
                    None => oldest.remove(&file),
                };
            }
            // Claimed meanwhile, unreadable, or nothing left: leave it.
            _ => {
                skipped.insert(file);
            }
        }
    }
    removed
}

/// Opens the store `file` while its partition is not claimed, runs `operation` and
/// closes it before the registry lock is released.
fn with_store<T>(
    file: &Path,
    operation: impl FnOnce(&mut SnapshotStore) -> Option<T>,
) -> Option<T> {
    let folder = file.parent()?;
    unless_claimed(folder, || {
        let mut store = SnapshotStore::open(file).ok()?;
        let result = operation(&mut store);
        drop(store);
        result
    })
}

#[cfg(test)]
mod tests {
    use kd_api::{Kind, ObjectKey};
    use kd_core::store::{SnapshotBatch, TrackedChange};

    use super::*;

    const NOW: UnixMillis = 1_800_000_000_000;

    fn partition(root: &Path, digit: char) -> PathBuf {
        let folder = root.join(digit.to_string().repeat(64));
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn write(path: &Path, modified_at: UnixMillis) {
        fs::write(path, b"x").unwrap();
        set_modified(path, modified_at);
    }

    fn set_modified(path: &Path, at: UnixMillis) {
        let time = UNIX_EPOCH + Duration::from_millis(u64::try_from(at).unwrap());
        fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(time)
            .unwrap();
    }

    #[test]
    fn unused_partitions_and_old_copies_go_and_the_rest_stays() {
        let root = tempfile::tempdir().unwrap();
        let cache = root.path();
        let partitions = &cache.join(PARTITIONS_DIR);
        let old = NOW - 31 * DAY_MS;
        let unused = partition(partitions, 'a');
        write(&unused.join("unconfirmed.sqlite"), old);
        write(&unused.join("latest"), old);
        let recent = partition(partitions, 'b');
        write(&recent.join("unconfirmed.sqlite"), NOW - DAY_MS);
        let expired_copy = format!("unconfirmed.sqlite.corrupt-{}", NOW - 8 * DAY_MS);
        write(&recent.join(&expired_copy), old);
        write(&recent.join(format!("{expired_copy}-wal")), old);
        let fresh_copy = format!("unconfirmed.sqlite.corrupt-{}", NOW - DAY_MS);
        write(&recent.join(&fresh_copy), old);
        let claimed = partition(partitions, 'c');
        let claimed_store = claimed.join("unconfirmed.sqlite");
        write(&claimed_store, old);
        // Names the layout never writes are not touched.
        let foreign = partitions.join("notes");
        fs::create_dir_all(&foreign).unwrap();
        write(&foreign.join("unconfirmed.sqlite"), old);

        let claim = claim(Some(&claimed_store));
        let report = evict(cache, NOW, &EvictionLimits::default());
        drop(claim);

        assert_eq!((report.partitions_removed, report.copies_removed), (1, 2));
        assert!(!unused.exists());
        assert!(recent.join("unconfirmed.sqlite").exists());
        assert!(recent.join(&fresh_copy).exists());
        assert!(!recent.join(&expired_copy).exists());
        assert!(claimed_store.exists());
        assert!(foreign.join("unconfirmed.sqlite").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_a_folder_is_never_followed() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let target = outside.path().join("keep");
        write(&target, NOW - 400 * DAY_MS);
        let partitions = root.path().join(PARTITIONS_DIR);
        fs::create_dir_all(&partitions).unwrap();
        std::os::unix::fs::symlink(outside.path(), partitions.join("d".repeat(64))).unwrap();
        let quarantine = root.path().join(QUARANTINE_DIR);
        fs::create_dir_all(&quarantine).unwrap();
        std::os::unix::fs::symlink(outside.path(), quarantine.join("partitions-1")).unwrap();
        evict(root.path(), NOW, &EvictionLimits::default());
        assert!(target.exists());
    }

    /// A store file with `count` journal entries received from `from` on.
    fn store_with_journal(path: &Path, from: UnixMillis, count: u32) {
        let mut store = SnapshotStore::open(path).unwrap();
        let mut batch = SnapshotBatch::new();
        for index in 0..count {
            let key =
                ObjectKey::namespaced(Kind::ExternalSecret, "payments", &format!("es-{index}"));
            let at = from + i64::from(index);
            batch.push_journal(key, at, TrackedChange::Refreshed { refresh_time: at });
        }
        batch.flush(&mut store, from).unwrap();
        store.checkpoint().unwrap();
    }

    fn journal_len(path: &Path) -> usize {
        SnapshotStore::open(path)
            .unwrap()
            .read_journal()
            .unwrap()
            .len()
    }

    #[test]
    fn above_the_cap_the_oldest_journal_entries_go_first() {
        let root = tempfile::tempdir().unwrap();
        let cache = root.path();
        let partitions = &cache.join(PARTITIONS_DIR);
        // The files are written now: an older date would make them unused.
        let now = crate::clock::system_now();
        let older = partition(partitions, 'e').join("unconfirmed.sqlite");
        let newer = partition(partitions, 'f').join("unconfirmed.sqlite");
        store_with_journal(&older, now - 2 * DAY_MS, 20_000);
        store_with_journal(&newer, now - DAY_MS, 20_000);
        let total = total_bytes(cache);
        let limits = EvictionLimits {
            max_total_bytes: total - total / 8,
            trim_rows: 2_000,
            ..EvictionLimits::default()
        };
        let report = evict(cache, now, &limits);
        assert!(report.journal_entries_removed > 0, "{report:?}");
        assert!(report.total_bytes <= limits.max_total_bytes, "{report:?}");
        assert!(journal_len(&older) < 20_000);
        assert_eq!(journal_len(&newer), 20_000);
    }

    #[test]
    fn quarantined_caches_expire_and_go_first_above_the_cap() {
        let root = tempfile::tempdir().unwrap();
        let cache = root.path();
        let quarantine = cache.join(QUARANTINE_DIR);
        let quarantined = |name: &str| {
            let folder = quarantine.join(name).join("a".repeat(64));
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("unconfirmed.sqlite"), vec![0_u8; 4_096]).unwrap();
            folder.parent().unwrap().to_path_buf()
        };
        let expired = quarantined(&format!("partitions-{}", NOW - 8 * DAY_MS));
        let older = quarantined(&format!("partitions-{}", NOW - 2 * DAY_MS));
        let newer = quarantined(&format!("partitions-{}-2", NOW - DAY_MS));
        let foreign = quarantine.join("notes");
        fs::create_dir_all(&foreign).unwrap();
        assert_eq!(total_bytes(cache), 3 * 4_096);

        let limits = EvictionLimits {
            max_total_bytes: 4_096,
            ..EvictionLimits::default()
        };
        let report = evict(cache, NOW, &limits);
        assert_eq!(report.quarantines_removed, 2, "{report:?}");
        assert!(!expired.exists() && !older.exists());
        assert!(newer.exists());
        assert!(
            foreign.exists(),
            "a name the app never writes is not touched"
        );
        assert_eq!(report.total_bytes, 4_096);
    }

    #[test]
    fn copy_names_are_read_strictly() {
        assert_eq!(quarantine_time("partitions-12"), Some(12));
        assert_eq!(quarantine_time("partitions-12-3"), Some(12));
        assert_eq!(quarantine_time("partitions-12-"), None);
        assert_eq!(quarantine_time("partitions-x"), None);
        assert_eq!(quarantine_time("other-12"), None);
        assert_eq!(copy_time("unconfirmed.sqlite.corrupt-12"), Some(12));
        assert_eq!(copy_time("unconfirmed.sqlite.corrupt-12-shm"), Some(12));
        assert_eq!(copy_time("unconfirmed.sqlite.corrupt-"), None);
        assert_eq!(copy_time("unconfirmed.sqlite.corrupt-12x"), None);
        assert_eq!(copy_time("../x.sqlite.corrupt-12"), None);
        assert_eq!(copy_time("unconfirmed.sqlite"), None);
    }
}
