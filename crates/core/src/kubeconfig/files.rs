//! Reading kubeconfig files and the files they name (read only, never written).

use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

/// The largest kubeconfig (or CA file) read; larger files are refused rather than loaded.
pub(super) const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;

/// What one entry of the source list turned out to be.
pub(super) enum SourceEntry {
    /// The path does not exist: skipped, like kubectl does for a `KUBECONFIG` list
    /// (unless the path was named by a `--kubeconfig` flag).
    Missing,
    /// A regular file (or anything that is not a directory), as an absolute path.
    File(PathBuf),
    /// The non-hidden regular files of a directory (an extra directory of the settings),
    /// as absolute paths in name order.
    Directory(Vec<PathBuf>),
}

/// Looks at one path without listing it: its absolute form (lexical, no link resolved)
/// and what it is (links followed), `None` when it does not exist. A directory is
/// never read here: a file opened in the app that became a folder is refused without
/// listing it (no macOS access prompt for a protected folder, no wait on the entries
/// of a network mount).
pub(super) fn look(path: &Path) -> io::Result<Option<(PathBuf, std::fs::Metadata)>> {
    let absolute = std::path::absolute(path)?;
    match std::fs::metadata(&absolute) {
        Ok(metadata) => Ok(Some((absolute, metadata))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Looks at one source path. A directory gives its non-hidden regular files, sorted by
/// name.
pub(super) fn expand(path: &Path) -> io::Result<SourceEntry> {
    let Some((absolute, metadata)) = look(path)? else {
        return Ok(SourceEntry::Missing);
    };
    if !metadata.is_dir() {
        return Ok(SourceEntry::File(absolute));
    }
    let mut files = Vec::new();
    for entry in std::fs::read_dir(&absolute)? {
        let entry = entry?;
        let hidden = entry.file_name().to_string_lossy().starts_with('.');
        // `metadata` follows symbolic links, so a link to a file counts as a file.
        let is_file = std::fs::metadata(entry.path()).is_ok_and(|meta| meta.is_file());
        if !hidden && is_file {
            files.push(entry.path());
        }
    }
    files.sort();
    Ok(SourceEntry::Directory(files))
}

/// Reads a whole file, refusing one larger than [`MAX_FILE_BYTES`] and anything that is
/// not a regular file, which is never opened: a FIFO, a socket or a device can make
/// the read wait forever (a FIFO without a writer, `/dev/ptmx`, `/dev/tty`) or never
/// end (`/dev/zero`), and a kubeconfig, or a file it names, picked in "Open a
/// kubeconfig file…" must never hold the app. A pipe could only be read once anyway,
/// and the app reads a kubeconfig several times. `/dev/null`, named explicitly, reads
/// as an empty file without being opened (`KUBECONFIG=/dev/null`, as with kubectl).
pub(crate) fn read_capped(path: &Path) -> io::Result<Vec<u8>> {
    if !std::fs::metadata(path)?.is_file() {
        if is_dev_null(path) {
            return Ok(Vec::new());
        }
        return Err(not_a_regular_file());
    }
    let file = File::open(path)?;
    // The path may have changed since it was looked at: the file opened decides.
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(not_a_regular_file());
    }
    // Its whole size at once: a buffer that grows leaves pieces of a key behind it.
    let size = usize::try_from(metadata.len().min(MAX_FILE_BYTES)).unwrap_or_default();
    let mut bytes = Vec::with_capacity(size + 1);
    file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "file larger than the kubeconfig limit",
        ));
    }
    Ok(bytes)
}

/// The refusal of a path that is not a regular file.
fn not_a_regular_file() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "not a regular file")
}

/// Whether `path` is `/dev/null` (through any link).
fn is_dev_null(path: &Path) -> bool {
    std::fs::canonicalize(path).is_ok_and(|real| real == Path::new("/dev/null"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `read_capped` on a thread, with its error kind: `None` when it still runs after
    /// 5 s.
    #[cfg(unix)]
    fn read_in_time(path: &Path) -> Option<Result<Vec<u8>, io::ErrorKind>> {
        let (done, wait) = std::sync::mpsc::channel();
        let path = path.to_path_buf();
        std::thread::spawn(move || {
            let _ = done.send(read_capped(&path).map_err(|error| error.kind()));
        });
        wait.recv_timeout(std::time::Duration::from_secs(5)).ok()
    }

    /// A FIFO (nobody writes to it) is refused at once instead of blocking the caller;
    /// a regular file and `/dev/null` are read as before.
    #[cfg(unix)]
    #[test]
    fn a_fifo_is_refused_without_waiting() {
        let dir = tempfile::tempdir().expect("a temp folder");
        let fifo = dir.path().join("config");
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .expect("mkfifo runs");
        assert!(made.success());
        assert_eq!(
            read_in_time(&fifo).expect("read_capped returns without a writer"),
            Err(io::ErrorKind::InvalidInput)
        );
        let file = dir.path().join("plain");
        std::fs::write(&file, b"kind: Config").expect("write");
        assert_eq!(read_capped(&file).expect("a file"), b"kind: Config");
        assert!(
            read_capped(Path::new("/dev/null"))
                .expect("/dev/null")
                .is_empty()
        );
    }

    /// `look` never lists a folder: one that cannot be listed (mode 0o300: looked at,
    /// never read) is seen as a folder, where `expand`, which lists it, fails. A missing
    /// path is `None`; a file gives its absolute path.
    #[cfg(unix)]
    #[test]
    fn look_never_lists_a_folder() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("a temp folder");
        let folder = dir.path().join("closed");
        std::fs::create_dir(&folder).expect("a folder");
        std::fs::write(folder.join("inside.yaml"), b"kind: Config").expect("write");
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o300)).expect("chmod");
        let looked = look(&folder).map(|found| found.map(|(path, meta)| (path, meta.is_dir())));
        let listed = expand(&folder).map(|_| ()).map_err(|error| error.kind());
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700))
            .expect("chmod back");
        assert_eq!(looked.expect("looked at"), Some((folder.clone(), true)));
        assert_eq!(listed, Err(io::ErrorKind::PermissionDenied));
        assert!(
            look(&dir.path().join("missing"))
                .expect("looked at")
                .is_none()
        );
        let file = folder.join("inside.yaml");
        let (path, meta) = look(&file).expect("looked at").expect("a file");
        assert_eq!(path, file);
        assert!(meta.is_file());
    }

    /// Only a regular file is read (a link to one too): a device that blocks
    /// (`/dev/ptmx`) or never ends (`/dev/zero`) and a folder are refused at once,
    /// without being opened. `/dev/null` reads as an empty file, through a link too.
    #[cfg(unix)]
    #[test]
    fn only_a_regular_file_is_read() {
        let dir = tempfile::tempdir().expect("a temp folder");
        for device in ["/dev/zero", "/dev/random", "/dev/ptmx", "/dev/tty"] {
            let device = Path::new(device);
            if !device.exists() {
                continue;
            }
            assert_eq!(
                read_in_time(device).expect("a device is refused without waiting"),
                Err(io::ErrorKind::InvalidInput),
                "{}",
                device.display()
            );
            // Through a link: the same.
            let link = dir.path().join(device.file_name().expect("a name"));
            std::os::unix::fs::symlink(device, &link).expect("a link");
            assert_eq!(
                read_in_time(&link).expect("a link to a device is refused at once"),
                Err(io::ErrorKind::InvalidInput)
            );
        }
        assert_eq!(
            read_capped(dir.path()).map_err(|error| error.kind()),
            Err(io::ErrorKind::InvalidInput)
        );
        let file = dir.path().join("plain");
        std::fs::write(&file, b"kind: Config").expect("write");
        let link = dir.path().join("to-plain");
        std::os::unix::fs::symlink(&file, &link).expect("a link");
        assert_eq!(
            read_capped(&link).expect("a link to a file"),
            b"kind: Config"
        );
        let null = dir.path().join("to-null");
        std::os::unix::fs::symlink("/dev/null", &null).expect("a link");
        assert!(read_capped(&null).expect("/dev/null").is_empty());
        let missing = dir.path().join("missing");
        assert_eq!(
            read_capped(&missing).map_err(|error| error.kind()),
            Err(io::ErrorKind::NotFound)
        );
    }
}
