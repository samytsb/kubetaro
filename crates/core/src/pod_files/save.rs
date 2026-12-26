//! Writes what comes out of a container on the disk of the user: one file, or the files of
//! an archive, in a folder made for them.
//!
//! # What an archive can do
//!
//! Nothing outside its folder. The container wrote it, and a container can be anybody's:
//!
//! - every name is read piece by piece. One that is absolute, or that has a `..`, is one the
//!   app never asked for: the copy stops and nothing of it is kept;
//! - the folder is new, and only its owner can enter it. Every file and every folder in it is
//!   created, never opened: a name that is there already is left out and counted;
//! - no link exists while files are written, so no file is written through one. The links are
//!   made last, and only the ones that lead to something of the copy, in the copy. A
//!   file system that joins two names (`A` and `a`) could still lead one elsewhere: each is
//!   followed once it is made, and removed when it leaves;
//! - rights, owners and dates of the archive are not taken: a file is for its owner only
//!   (0600), and never a program.
//!
//! A copy that does not finish leaves nothing. Until it is whole it is named `….part`: an
//! app that is killed meanwhile leaves no file that looks whole.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use kd_api::pod_files::{CopyDone, FilesEnd, LeftOut, MAX_COPY_BYTES, MAX_COPY_ENTRIES};

use super::tar::{Entry, Kind, Reader, Sink, Stop};

/// How many names are tried before giving up (`app.log`, `app-1.log`, `app-2.log`…).
const MAX_SUFFIX: u32 = 999;

/// The longest name given to what is saved, in bytes: a suffix still fits in 255.
const MAX_NAME_BYTES: usize = 200;

/// The end of the name of a copy that is not whole.
const UNFINISHED: &str = ".part";

/// The longest name a file system holds, in bytes.
const MAX_PART_BYTES: usize = 255;

/// The most links followed to know where one leads.
const MAX_HOPS: usize = 40;

/// The longest first line (a size).
const MAX_FIRST_LINE: usize = 64;

/// The limits of one copy.
#[derive(Debug, Clone, Copy)]
pub(super) struct Limits {
    pub(super) bytes: u64,
    pub(super) entries: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            bytes: MAX_COPY_BYTES,
            entries: MAX_COPY_ENTRIES,
        }
    }
}

/// What the disk of this computer said, without any path.
pub(super) fn disk(error: &std::io::Error) -> FilesEnd {
    FilesEnd::Disk {
        reason: error.to_string(),
    }
}

/// What a copy is saved as.
enum Place {
    File(File),
    Folder(Box<Archive>),
}

/// A folder being saved: its archive, read as it comes.
struct Archive {
    reader: Reader,
    tree: Tree,
}

/// One copy being saved: the first line of the script (a size), then the content.
pub(super) struct Saver {
    /// Where it is written, until it is whole.
    path: PathBuf,
    /// The folder it is saved in, and the name it takes there.
    into: PathBuf,
    name: String,
    place: Place,
    limits: Limits,
    /// The first line, until it is whole.
    first: Option<Vec<u8>>,
    /// The bytes the first line announced.
    total: Option<u64>,
    /// The bytes of the content so far.
    moved: u64,
}

impl Saver {
    /// Makes the file, or the folder, that `name` is written in until it is whole, in
    /// `into`: never one that is there.
    pub(super) fn new(
        into: &Path,
        name: &str,
        folder: bool,
        limits: Limits,
    ) -> Result<Saver, FilesEnd> {
        let name = saved_name(name);
        let (path, place) = free_name(&name, folder, |name| {
            let path = into.join(format!("{name}{UNFINISHED}"));
            let place = if folder {
                make_folder(&path)?;
                Place::Folder(Box::new(Archive {
                    reader: Reader::new(),
                    tree: Tree::new(path.clone(), limits),
                }))
            } else {
                Place::File(make_file(&path)?)
            };
            Ok((path, place))
        })?;
        Ok(Saver {
            path,
            into: into.to_path_buf(),
            name,
            place,
            limits,
            first: Some(Vec::new()),
            total: None,
            moved: 0,
        })
    }

    /// The bytes announced, once the first line is read.
    pub(super) fn total(&self) -> Option<u64> {
        self.total
    }

    /// The bytes of the content so far.
    pub(super) fn moved(&self) -> u64 {
        self.moved
    }

    /// Takes the next bytes the container wrote.
    pub(super) fn write(&mut self, mut bytes: &[u8]) -> Result<(), FilesEnd> {
        if let Some(line) = &mut self.first {
            let end = bytes.iter().position(|byte| *byte == b'\n');
            line.extend_from_slice(&bytes[..end.unwrap_or(bytes.len())]);
            if line.len() > MAX_FIRST_LINE {
                return Err(FilesEnd::Unreadable);
            }
            let Some(end) = end else {
                return Ok(());
            };
            let text = String::from_utf8_lossy(line).into_owned();
            self.first = None;
            bytes = &bytes[end + 1..];
            self.announced(&text)?;
        }
        self.moved += bytes.len() as u64;
        if self.moved > self.limits.bytes {
            return Err(FilesEnd::TooLarge);
        }
        match &mut self.place {
            Place::File(file) => file.write_all(bytes).map_err(|error| disk(&error)),
            Place::Folder(archive) => {
                let Archive { reader, tree } = &mut **archive;
                reader.read(bytes, tree).map_err(|stopped| match stopped {
                    Stop::Unreadable => FilesEnd::Unreadable,
                    Stop::Sink(end) => end,
                })
            }
        }
    }

    /// The first line: the size of the file, or the KB of the folder (nothing when `du` did
    /// not say).
    fn announced(&mut self, line: &str) -> Result<(), FilesEnd> {
        let line = line.trim();
        let total = match self.place {
            Place::File(_) => Some(line.parse().map_err(|_| FilesEnd::Unreadable)?),
            Place::Folder(_) => line
                .parse::<u64>()
                .ok()
                .map(|blocks| blocks.saturating_mul(1_024)),
        };
        if total.is_some_and(|total| total > self.limits.bytes) {
            return Err(FilesEnd::TooLarge);
        }
        self.total = total;
        Ok(())
    }

    /// The container wrote everything: checks that the copy is whole, and says what it is.
    /// `complained`: `tar` could not read everything.
    pub(super) fn finish(self, complained: bool) -> Result<CopyDone, FilesEnd> {
        let whole = match &self.place {
            // A file that grows meanwhile (a log) may be longer, never shorter.
            Place::File(_) => self.total.is_some_and(|total| self.moved >= total),
            Place::Folder(archive) => archive.reader.ended(),
        };
        if !whole {
            self.discard();
            return Err(FilesEnd::Incomplete);
        }
        let (folder, files, left_out) = match self.place {
            Place::File(_) => (false, 1, LeftOut::default()),
            Place::Folder(archive) => {
                let mut tree = archive.tree;
                tree.make_links();
                let left_out = LeftOut {
                    unread: complained,
                    ..tree.left_out
                };
                (true, tree.files_written, left_out)
            }
        };
        let named = free_name(&self.name, folder, |name| {
            let place = self.into.join(name);
            take_name(&self.path, &place, folder)?;
            Ok(place)
        });
        if named.is_err() {
            remove(&self.path, folder);
        }
        Ok(CopyDone {
            place: Some(named?),
            files,
            left_out,
        })
    }

    /// Removes what was written. The folder holds no link yet, and `remove_dir_all` follows
    /// none.
    pub(super) fn discard(self) {
        let folder = matches!(self.place, Place::Folder(_));
        // Windows removes no file that is open.
        drop(self.place);
        remove(&self.path, folder);
    }
}

/// Removes an unfinished copy.
fn remove(path: &Path, folder: bool) {
    let removed = if folder {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    };
    if let Err(error) = removed {
        tracing::warn!(error = %error.kind(), "an unfinished copy could not be removed");
    }
}

/// Calls `make` with `name`, then with `name` and a number, until one is free.
fn free_name<T>(
    name: &str,
    folder: bool,
    mut make: impl FnMut(&str) -> std::io::Result<T>,
) -> Result<T, FilesEnd> {
    for suffix in 0..=MAX_SUFFIX {
        match make(&with_suffix(name, folder, suffix)) {
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            made => return made.map_err(|error| disk(&error)),
        }
    }
    Err(disk(&ErrorKind::AlreadyExists.into()))
}

/// Gives the name `place` to `path`. The name is taken first, with an empty file or folder: a
/// rename alone would replace what is there. When the rename fails, the name is given back.
fn take_name(path: &Path, place: &Path, folder: bool) -> std::io::Result<()> {
    if folder {
        make_folder(place)?;
        // Windows moves no folder over another, even an empty one.
        if cfg!(windows) {
            std::fs::remove_dir(place)?;
            return std::fs::rename(path, place);
        }
    } else {
        drop(make_file(place)?);
    }
    std::fs::rename(path, place).inspect_err(|_| {
        // Not `remove`: a folder that is not empty is somebody else's by then.
        let _ = if folder {
            std::fs::remove_dir(place)
        } else {
            std::fs::remove_file(place)
        };
    })
}

/// What an archive becomes on the disk.
struct Tree {
    root: PathBuf,
    limits: Limits,
    /// The folders made, by their path in the archive; the root is not one of them.
    folders: BTreeSet<Vec<String>>,
    /// The files written, in the same way.
    files: BTreeSet<Vec<String>>,
    /// The links to make, and where they say they lead.
    links: BTreeMap<Vec<String>, String>,
    /// The file being written; `None` while the content is of one left out.
    open: Option<File>,
    entries: u64,
    files_written: u64,
    left_out: LeftOut,
}

impl Sink for Tree {
    type Error = FilesEnd;

    fn entry(&mut self, entry: Entry) -> Result<(), FilesEnd> {
        self.open = None;
        self.entries += 1;
        if self.entries > self.limits.entries {
            return Err(FilesEnd::TooMany);
        }
        if entry.size > self.limits.bytes {
            return Err(FilesEnd::TooLarge);
        }
        let path = parts(&entry.name).ok_or(FilesEnd::Hostile)?;
        let Some((_, folder)) = path.split_last() else {
            // The folder itself (`./`): it is there. Anything else cannot take its place.
            return match entry.kind {
                Kind::Folder => Ok(()),
                _ => Err(FilesEnd::Hostile),
            };
        };
        if !self.folder(folder)? {
            self.left_out.names += 1;
            return Ok(());
        }
        match entry.kind {
            Kind::Folder => {
                if !self.folder(&path)? {
                    self.left_out.names += 1;
                }
            }
            Kind::File => match self.new_or_taken(make_file(&self.on_disk(&path)))? {
                Some(file) => {
                    self.open = Some(file);
                    self.files.insert(path);
                    self.files_written += 1;
                }
                None => self.left_out.names += 1,
            },
            Kind::SameAs(target) => {
                let target = parts(&target).ok_or(FilesEnd::Hostile)?;
                if !self.files.contains(&target) {
                    self.left_out.links += 1;
                    return Ok(());
                }
                // Both are names of this folder, and no link is in the way yet.
                let made = std::fs::hard_link(self.on_disk(&target), self.on_disk(&path));
                match self.new_or_taken(made)? {
                    Some(()) => {
                        self.files.insert(path);
                        self.files_written += 1;
                    }
                    None => self.left_out.names += 1,
                }
            }
            Kind::Link(target) => {
                self.links
                    .insert(path, String::from_utf8_lossy(&target).into_owned());
            }
            Kind::Special => self.left_out.special += 1,
        }
        Ok(())
    }

    fn content(&mut self, bytes: &[u8]) -> Result<(), FilesEnd> {
        match &mut self.open {
            Some(file) => file.write_all(bytes).map_err(|error| disk(&error)),
            None => Ok(()),
        }
    }
}

impl Tree {
    fn new(root: PathBuf, limits: Limits) -> Tree {
        Tree {
            root,
            limits,
            folders: BTreeSet::new(),
            files: BTreeSet::new(),
            links: BTreeMap::new(),
            open: None,
            entries: 0,
            files_written: 0,
            left_out: LeftOut::default(),
        }
    }

    /// Where the path of an archive is on this disk.
    fn on_disk(&self, path: &[String]) -> PathBuf {
        let mut place = self.root.clone();
        place.extend(path.iter().map(|part| disk_name(part, cfg!(windows))));
        place
    }

    /// Makes the folder `path` and those above it; `false` when something else has one of
    /// their names.
    fn folder(&mut self, path: &[String]) -> Result<bool, FilesEnd> {
        for length in 1..=path.len() {
            let above = &path[..length];
            if self.folders.contains(above) {
                continue;
            }
            let made = make_folder(&self.on_disk(above));
            if self.new_or_taken(made)?.is_none() {
                return Ok(false);
            }
            self.folders.insert(above.to_vec());
        }
        Ok(true)
    }

    /// `None` when the name is taken, or is one this disk cannot hold.
    fn new_or_taken<T>(&self, made: std::io::Result<T>) -> Result<Option<T>, FilesEnd> {
        match made {
            Ok(made) => Ok(Some(made)),
            Err(error) => match error.kind() {
                ErrorKind::AlreadyExists | ErrorKind::InvalidFilename | ErrorKind::InvalidInput => {
                    Ok(None)
                }
                _ => Err(disk(&error)),
            },
        }
    }

    /// Makes the links that lead to something of the copy, once every file is written.
    fn make_links(&mut self) {
        self.open = None;
        let root = self.root.canonicalize();
        let mut made = Vec::new();
        for (path, target) in &self.links {
            let place = self.on_disk(path);
            if self.leads_inside(path, target) && make_link(target, &place) {
                made.push(place);
            } else {
                self.left_out.links += 1;
            }
        }
        for place in made {
            let inside = match (&root, place.canonicalize()) {
                (Ok(root), Ok(end)) => end.starts_with(root),
                _ => false,
            };
            if !inside {
                // The link itself, not what it leads to.
                let _ = std::fs::remove_file(&place);
                self.left_out.links += 1;
            }
        }
    }

    /// Whether the link `path` to `target` ends on a file or a folder of the copy, without
    /// ever leaving it on the way.
    fn leads_inside(&self, path: &[String], target: &str) -> bool {
        let Some((_, folder)) = path.split_last() else {
            return false;
        };
        let mut here = folder.to_vec();
        let mut ahead: Vec<String> = Vec::new();
        let follow = |ahead: &mut Vec<String>, target: &str| {
            let inside = !target.is_empty() && !target.starts_with('/') && !target.contains('\0');
            ahead.extend(target.rsplit('/').map(str::to_string));
            inside
        };
        if !follow(&mut ahead, target) {
            return false;
        }
        let mut hops = 0;
        while let Some(part) = ahead.pop() {
            match part.as_str() {
                "" | "." => continue,
                ".." => {
                    if here.pop().is_none() {
                        return false;
                    }
                    continue;
                }
                _ => here.push(part),
            }
            if let Some(next) = self.links.get(&here) {
                hops += 1;
                here.pop();
                if hops > MAX_HOPS || !follow(&mut ahead, next) {
                    return false;
                }
            } else if !self.folders.contains(&here) && !self.files.contains(&here) {
                return false;
            }
        }
        true
    }
}

/// The parts of a name of an archive; `None` when it leaves the folder of the archive: it is
/// absolute, or has a `..`.
fn parts(name: &[u8]) -> Option<Vec<String>> {
    if name.first() == Some(&b'/') {
        return None;
    }
    let mut parts = Vec::new();
    for part in name.split(|byte| *byte == b'/') {
        match part {
            b"" | b"." => {}
            b".." => return None,
            part => parts.push(String::from_utf8_lossy(part).into_owned()),
        }
    }
    Some(parts)
}

/// The name of a part of an archive on this disk. Windows reads some characters and some
/// names in its own way (`..\x`, `a:b`, `CON`): they are changed there.
fn disk_name(part: &str, windows: bool) -> String {
    if !windows {
        return part.to_string();
    }
    let mut name: String = part
        .chars()
        .map(|letter| match letter {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            letter if letter.is_control() => '_',
            letter => letter,
        })
        .collect();
    if name.ends_with(['.', ' ']) {
        name.pop();
        name.push('_');
    }
    let stem = name.split('.').next().unwrap_or_default().trim_end();
    let reserved = ["CON", "PRN", "AUX", "NUL"]
        .iter()
        .any(|device| stem.eq_ignore_ascii_case(device))
        || (stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit()
            && ["COM", "LPT"]
                .iter()
                .any(|device| stem.is_char_boundary(3) && stem[..3].eq_ignore_ascii_case(device)));
    if reserved {
        name.insert(0, '_');
    }
    name
}

/// The name of a copy on this disk: the one it has in the container, without what a file
/// manager would read or hide (control characters, a direction of writing), and short enough.
fn saved_name(name: &str) -> String {
    let shown: String = kd_api::text::display_safe(name)
        .chars()
        .map(|letter| match letter {
            '/' | '\\' => '_',
            letter if letter.is_control() => '_',
            letter => letter,
        })
        .collect();
    let mut name = disk_name(shown.trim(), cfg!(windows));
    while name.len() > MAX_NAME_BYTES {
        name.pop();
    }
    match name.as_str() {
        "" | "." | ".." => String::from("copy"),
        _ => name,
    }
}

/// `app.log`, then `app-1.log`; `conf.d`, then `conf.d-1` for a folder.
fn with_suffix(name: &str, folder: bool, suffix: u32) -> String {
    if suffix == 0 {
        return name.to_string();
    }
    match name.rsplit_once('.') {
        Some((stem, extension)) if !folder && !stem.is_empty() => {
            format!("{stem}-{suffix}.{extension}")
        }
        _ => format!("{name}-{suffix}"),
    }
}

/// Makes a file only its owner can read; never opens one that is there.
fn make_file(path: &Path) -> std::io::Result<File> {
    fits(path)?;
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

/// Makes a folder only its owner can enter.
fn make_folder(path: &Path) -> std::io::Result<()> {
    fits(path)?;
    #[cfg_attr(not(unix), expect(unused_mut, reason = "only Unix sets the rights"))]
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)
}

/// Whether a file system can hold the last name of `path`.
fn fits(path: &Path) -> std::io::Result<()> {
    match path.file_name() {
        Some(name) if name.len() <= MAX_PART_BYTES => Ok(()),
        _ => Err(ErrorKind::InvalidFilename.into()),
    }
}

/// Makes a symbolic link; `false` when it cannot (Windows keeps them for administrators).
#[cfg(unix)]
fn make_link(target: &str, place: &Path) -> bool {
    std::os::unix::fs::symlink(target, place).is_ok()
}

#[cfg(not(unix))]
fn make_link(_target: &str, _place: &Path) -> bool {
    false
}

#[cfg(test)]
mod tests;
