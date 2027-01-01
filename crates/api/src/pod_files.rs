//! The files of a container: one folder at a time, and the copy that runs.
//!
//! A container can hold the files of a mounted Secret. The types here hold names, paths and
//! owners, so none can be serialized, and their `Debug` gives counts and states, never a
//! name: they cannot end in a log, the disk cache, the diagnostic report or the assistant by
//! accident. They are in no command and no event of the host either: a UI reads them from
//! its handle, as it reads the screen of a shell ([`crate::pod_shell`]).

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use crate::UnixMillis;
use crate::key::ObjectKey;
use crate::pod_shell::ShellEnd;

/// The most bytes one copy moves, either way. Said before a copy starts.
pub const MAX_COPY_BYTES: u64 = 5 * 1024 * 1024 * 1024;

/// The most files, folders and links the copy of one folder makes. Said with the first one.
pub const MAX_COPY_ENTRIES: u64 = 100_000;

/// The most entries of a folder the app lists.
pub const MAX_LISTED: usize = 5_000;

/// The longest path the app sends, in bytes (`PATH_MAX` of Linux, without its last NUL).
pub const MAX_PATH_BYTES: usize = 4_095;

/// The number of one copy, unique for the whole life of the app.
pub type CopyId = u64;

/// The folders the kernel makes up. Copied whole they have no end, or block.
const KERNEL_FOLDERS: [&str; 3] = ["/proc", "/sys", "/dev"];

/// An absolute path of a container without `.`, `..`, doubled or last slashes, from what a
/// person typed in `folder`. `None` when it holds a NUL, or is too long: no program could be
/// given it.
///
/// `..` is taken off the text, as the location bar of a file manager does, and not followed
/// through a link.
pub fn clean_path(folder: &str, typed: &str) -> Option<String> {
    if typed.contains('\0') {
        return None;
    }
    let base = if typed.starts_with('/') { "" } else { folder };
    let mut parts: Vec<&str> = Vec::new();
    for part in base.split('/').chain(typed.split('/')) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            name => parts.push(name),
        }
    }
    let path = format!("/{}", parts.join("/"));
    (path.len() <= MAX_PATH_BYTES).then_some(path)
}

/// The path of `name` in `folder`. The name is one name, whatever it holds: nothing in it is
/// read.
pub fn child_path(folder: &str, name: &str) -> String {
    match folder {
        "/" => format!("/{name}"),
        _ => format!("{folder}/{name}"),
    }
}

/// The folder that holds `path`; `None` for `/`.
pub fn parent_path(path: &str) -> Option<&str> {
    match path.rsplit_once('/')? {
        ("", "") => None,
        ("", _) => Some("/"),
        (parent, _) => Some(parent),
    }
}

/// The last name of `path`; `None` for `/`.
pub fn last_name(path: &str) -> Option<&str> {
    path.rsplit('/').next().filter(|name| !name.is_empty())
}

/// Whether `path` is a folder the kernel makes up, is in one, or holds them all (`/`): it is
/// read one file at a time.
pub fn is_kernel_folder(path: &str) -> bool {
    path == "/"
        || KERNEL_FOLDERS.iter().any(|folder| {
            path.strip_prefix(folder)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        })
}

/// What an entry of a folder is.
#[derive(Clone, PartialEq, Eq)]
pub enum FileKind {
    /// A folder.
    Folder,
    /// A file.
    File,
    /// A symbolic link.
    Link {
        /// Where it says it leads, as it is written.
        target: String,
        /// What is there.
        to: LinkTo,
    },
    /// A device, a socket, a pipe.
    Special,
}

/// What a link leads to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkTo {
    /// A folder.
    Folder,
    /// A file, with its size.
    File {
        /// Its size in bytes.
        size: u64,
    },
    /// A device, a socket, a pipe.
    Special,
    /// Nothing the account of the container can see.
    Nothing,
}

/// One entry of a folder.
#[derive(Clone, PartialEq, Eq)]
pub struct FileEntry {
    /// Its name, as the container holds it: it can hold spaces, quotes, new lines, control
    /// characters. Clean it for display.
    pub name: String,
    /// Whether [`Self::name`] is the exact name. A name that is not UTF-8 cannot be sent to
    /// the cluster: it is shown, and neither opened nor copied.
    pub exact: bool,
    /// What it is.
    pub kind: FileKind,
    /// Its size in bytes (of the link itself, for a link).
    pub size: u64,
    /// When its content last changed.
    pub modified: UnixMillis,
    /// Its owner: a name, or a number the image has no name for.
    pub owner: String,
    /// Its group, in the same way.
    pub group: String,
    /// The twelve bits of its rights.
    pub mode: u32,
}

impl FileEntry {
    /// Whether it opens as a folder (a link to one too).
    pub fn opens(&self) -> bool {
        self.exact
            && matches!(
                self.kind,
                FileKind::Folder
                    | FileKind::Link {
                        to: LinkTo::Folder,
                        ..
                    }
            )
    }

    /// The size of the file it is, or leads to; `None` when it is not a file.
    pub fn file_size(&self) -> Option<u64> {
        match self.kind {
            FileKind::File => Some(self.size),
            FileKind::Link {
                to: LinkTo::File { size },
                ..
            } => Some(size),
            _ => None,
        }
    }

    /// Its rights as `ls -l` writes them, without the first letter (`rwxr-xr-x`).
    pub fn rights(&self) -> String {
        let bit = |mask: u32, letter: char| if self.mode & mask == 0 { '-' } else { letter };
        // The execute bit shares its place with setuid, setgid and sticky.
        let last = |run: u32, special: u32, both: char, alone: char| match (
            self.mode & run != 0,
            self.mode & special != 0,
        ) {
            (true, true) => both,
            (false, true) => alone,
            (true, false) => 'x',
            (false, false) => '-',
        };
        [
            bit(0o400, 'r'),
            bit(0o200, 'w'),
            last(0o100, 0o4000, 's', 'S'),
            bit(0o040, 'r'),
            bit(0o020, 'w'),
            last(0o010, 0o2000, 's', 'S'),
            bit(0o004, 'r'),
            bit(0o002, 'w'),
            last(0o001, 0o1000, 't', 'T'),
        ]
        .into_iter()
        .collect()
    }
}

impl fmt::Debug for FileEntry {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("FileEntry")
    }
}

/// What a folder holds.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Folder {
    /// Its entries: the folders first, then by name.
    pub entries: Vec<FileEntry>,
    /// It holds more than [`MAX_LISTED`] entries: these are only some of them.
    pub more: bool,
    /// The account of the container may write in it.
    pub writable: bool,
    /// The image has `tar`: a folder can be copied.
    pub tar: bool,
}

impl fmt::Debug for Folder {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Folder({} entries)", self.entries.len())
    }
}

/// The folder on screen.
#[derive(Clone, PartialEq, Eq)]
pub struct FolderView {
    /// The Pod.
    pub pod: ObjectKey,
    /// The container.
    pub container: String,
    /// The path of the folder.
    pub path: String,
    /// What is known of it.
    pub state: FolderState,
}

impl fmt::Debug for FolderView {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "FolderView({:?})", self.state)
    }
}

/// Where the reading of a folder stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderState {
    /// The container is asked.
    Reading,
    /// It answered.
    Read(Arc<Folder>),
    /// It could not be read.
    Failed(FilesEnd),
}

/// Why a folder could not be read, or why a copy stopped.
#[derive(Clone, PartialEq, Eq)]
pub enum FilesEnd {
    /// The app is not connected to the cluster.
    Offline,
    /// The cluster, or the way to it, ended the command. [`ShellEnd::NoProgram`]: the image
    /// has no shell (a distroless image).
    Cluster(ShellEnd),
    /// The image has a shell, and not one of the programs the app needs.
    NoTool {
        /// `stat`, `tar`…
        name: &'static str,
    },
    /// Nothing at that path, or nothing the account of the container can see.
    NotFound,
    /// The path is a file.
    NotAFolder,
    /// The path is a folder, or neither a file nor a folder.
    NotAFile,
    /// The account of the container may not.
    Denied,
    /// A name is taken in the folder of the container, and was free when the popup opened.
    Taken,
    /// More than [`MAX_COPY_BYTES`].
    TooLarge,
    /// More than [`MAX_COPY_ENTRIES`].
    TooMany,
    /// Less arrived than announced: the copy is not whole.
    Incomplete,
    /// The archive holds a path that leaves the folder it is copied to.
    Hostile,
    /// What the container answered is not what these programs write.
    Unreadable,
    /// The disk of this computer refused.
    Disk {
        /// What the system said.
        reason: String,
    },
    /// A program of the container failed.
    Program {
        /// What it wrote, cleaned for display (empty: nothing).
        message: String,
    },
}

impl FilesEnd {
    /// Its name, for the log and the tests: never a path nor what a program wrote.
    pub fn name(&self) -> &'static str {
        match self {
            FilesEnd::Offline => "offline",
            FilesEnd::Cluster(end) => match end {
                ShellEnd::Exited { .. } => "exited",
                ShellEnd::Killed => "killed",
                ShellEnd::ConnectionLost => "connection_lost",
                ShellEnd::NoProgram => "no_shell",
                ShellEnd::Forbidden { .. } => "forbidden",
                ShellEnd::NotRunning => "not_running",
                ShellEnd::Unreachable => "unreachable",
                // A copy adds no debug container.
                ShellEnd::Debug(end) => end.name(),
                ShellEnd::Refused { .. } => "refused",
                ShellEnd::Failed { .. } => "failed",
            },
            FilesEnd::NoTool { .. } => "no_tool",
            FilesEnd::NotFound => "not_found",
            FilesEnd::NotAFolder => "not_a_folder",
            FilesEnd::NotAFile => "not_a_file",
            FilesEnd::Denied => "denied",
            FilesEnd::Taken => "taken",
            FilesEnd::TooLarge => "too_large",
            FilesEnd::TooMany => "too_many",
            FilesEnd::Incomplete => "incomplete",
            FilesEnd::Hostile => "hostile",
            FilesEnd::Unreadable => "unreadable",
            FilesEnd::Disk { .. } => "disk",
            FilesEnd::Program { .. } => "program",
        }
    }
}

impl fmt::Debug for FilesEnd {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "FilesEnd({})", self.name())
    }
}

/// What a copy moves, and which way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyKind {
    /// A file of the container to this computer.
    File,
    /// A folder of the container to this computer.
    Folder,
    /// A file of this computer into the container.
    Send,
}

/// The copy that runs, or the last one.
#[derive(Clone, PartialEq, Eq)]
pub struct FileCopy {
    /// Its number.
    pub id: CopyId,
    /// The Pod.
    pub pod: ObjectKey,
    /// The container.
    pub container: String,
    /// The path in the container: what is copied, or the file that is written.
    pub path: String,
    /// What it moves.
    pub kind: CopyKind,
    /// The bytes moved so far.
    pub moved: u64,
    /// The bytes to move, when they are known. For a folder it is what `du` counts: about
    /// the size of its files.
    pub total: Option<u64>,
    /// Where it stands.
    pub state: CopyState,
}

impl FileCopy {
    /// Whether it still moves bytes.
    pub fn runs(&self) -> bool {
        self.state == CopyState::Running
    }
}

impl fmt::Debug for FileCopy {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "FileCopy({}, {:?}, {:?})",
            self.id, self.kind, self.state
        )
    }
}

/// Where a copy stands.
#[derive(Clone, PartialEq, Eq)]
pub enum CopyState {
    /// It moves bytes.
    Running,
    /// It is whole.
    Done(CopyDone),
    /// The user stopped it: nothing of it was kept.
    Stopped,
    /// It failed: nothing of it was kept.
    Failed(FilesEnd),
}

impl fmt::Debug for CopyState {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CopyState::Running => formatter.write_str("Running"),
            CopyState::Done(_) => formatter.write_str("Done"),
            CopyState::Stopped => formatter.write_str("Stopped"),
            CopyState::Failed(end) => write!(formatter, "Failed({})", end.name()),
        }
    }
}

/// What a copy made.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct CopyDone {
    /// Where it is on this computer; `None` for a file sent.
    pub place: Option<PathBuf>,
    /// The files written.
    pub files: u64,
    /// What a folder holds and the copy does not.
    pub left_out: LeftOut,
}

impl fmt::Debug for CopyDone {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "CopyDone({} files)", self.files)
    }
}

/// What the copy of a folder left out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LeftOut {
    /// The links that lead out of the folder, or to nothing in it.
    pub links: u64,
    /// The devices, the sockets and the pipes.
    pub special: u64,
    /// The names this computer cannot hold beside the others (`Readme` and `README`).
    pub names: u64,
    /// `tar` could not read everything.
    pub unread: bool,
}

impl LeftOut {
    /// Whether the copy holds everything.
    pub fn is_nothing(self) -> bool {
        self == LeftOut::default()
    }
}

/// A file of this computer ready to be sent, as the popup shows it.
#[derive(Clone, PartialEq, Eq)]
pub struct SendFacts {
    /// The file of this computer.
    pub source: PathBuf,
    /// The path it takes in the container.
    pub path: String,
    /// Its size in bytes.
    pub size: u64,
    /// A file has that name now: it is replaced.
    pub replaces: bool,
}

impl fmt::Debug for SendFacts {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "SendFacts({} bytes)", self.size)
    }
}

/// Why a file of this computer cannot be sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendProblem {
    /// It cannot be read, or it is not a file.
    NotAFile,
    /// It is larger than [`MAX_COPY_BYTES`].
    TooLarge,
    /// Its name is not UTF-8, or its path in the container is too long.
    Name,
    /// A folder of the container has its name.
    FolderThere,
    /// The folder is no longer the one on screen.
    Moved,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(mode: u32) -> FileEntry {
        FileEntry {
            name: String::from("db-password"),
            exact: true,
            kind: FileKind::File,
            size: 12,
            modified: 0,
            owner: String::from("root"),
            group: String::from("root"),
            mode,
        }
    }

    #[test]
    fn a_typed_path_is_made_absolute_and_plain() {
        for (folder, typed, path) in [
            ("/", "/etc/nginx/", "/etc/nginx"),
            ("/etc", "nginx//conf.d/.", "/etc/nginx/conf.d"),
            ("/etc/nginx", "..", "/etc"),
            ("/etc", "../../../..", "/"),
            ("/etc", "", "/etc"),
            ("/etc", "/", "/"),
            // Names that a shell would read, and that nothing reads here.
            ("/data", "a b", "/data/a b"),
            ("/data", "-rf", "/data/-rf"),
            ("/data", "$(id); rm 'x' \"y\"", "/data/$(id); rm 'x' \"y\""),
            ("/data", "two\nlines", "/data/two\nlines"),
            ("/data", "~", "/data/~"),
        ] {
            assert_eq!(
                clean_path(folder, typed).as_deref(),
                Some(path),
                "{typed:?}"
            );
        }
        assert_eq!(clean_path("/", "a\0b"), None);
        assert_eq!(clean_path("/", &"x".repeat(MAX_PATH_BYTES)), None);
    }

    #[test]
    fn a_path_has_a_parent_and_a_last_name() {
        assert_eq!(child_path("/", "etc"), "/etc");
        assert_eq!(child_path("/etc", "a b"), "/etc/a b");
        assert_eq!(parent_path("/etc/nginx"), Some("/etc"));
        assert_eq!(parent_path("/etc"), Some("/"));
        assert_eq!(parent_path("/"), None);
        assert_eq!(last_name("/etc/nginx"), Some("nginx"));
        assert_eq!(last_name("/"), None);
    }

    #[test]
    fn the_folders_of_the_kernel_are_known() {
        for path in ["/", "/proc", "/proc/1/fd", "/sys", "/dev/shm"] {
            assert!(is_kernel_folder(path), "{path}");
        }
        for path in ["/etc", "/process", "/data/proc", "/system"] {
            assert!(!is_kernel_folder(path), "{path}");
        }
    }

    #[test]
    fn the_rights_read_as_ls_writes_them() {
        for (mode, rights) in [
            (0o644, "rw-r--r--"),
            (0o755, "rwxr-xr-x"),
            (0o000, "---------"),
            (0o1777, "rwxrwxrwt"),
            (0o4755, "rwsr-xr-x"),
            (0o2745, "rwxr-Sr-x"),
            (0o1666, "rw-rw-rwT"),
        ] {
            assert_eq!(entry(mode).rights(), rights);
        }
    }

    #[test]
    fn no_name_and_no_path_shows_in_a_debug_output() {
        let pod = ObjectKey::namespaced(crate::Kind::Pod, "payments", "api-0");
        let folder = Folder {
            entries: vec![entry(0o600)],
            ..Folder::default()
        };
        let view = FolderView {
            pod: pod.clone(),
            container: String::from("app"),
            path: String::from("/run/secrets/db-password"),
            state: FolderState::Read(Arc::new(folder)),
        };
        let copy = FileCopy {
            id: 1,
            pod,
            container: String::from("app"),
            path: String::from("/run/secrets/db-password"),
            kind: CopyKind::File,
            moved: 0,
            total: None,
            state: CopyState::Done(CopyDone {
                place: Some(PathBuf::from("/Users/kd/Downloads/db-password")),
                ..CopyDone::default()
            }),
        };
        let failed = CopyState::Failed(FilesEnd::Program {
            message: String::from("cat: /run/secrets/db-password: denied"),
        });
        let send = SendFacts {
            source: PathBuf::from("/Users/kd/db-password"),
            path: String::from("/tmp/db-password"),
            size: 3,
            replaces: false,
        };
        let printed = format!("{view:?} {copy:?} {failed:?} {send:?} {:?}", entry(0));
        assert!(!printed.contains("db-password"), "{printed}");
    }
}
