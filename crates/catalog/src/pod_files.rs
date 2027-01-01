//! The strings of the "Files" tab of a Pod: the folder shown, the copies, the file that is
//! sent, and why each of them can fail.

use crate::Catalog;

/// Keys of the tab, so that the UI never spells a key by hand.
pub mod keys {
    /// "Parent folder".
    pub const PARENT: &str = "pod_files.parent";
    /// "Type a path".
    pub const TYPE_PATH: &str = "pod_files.type_path";
    /// "Path".
    pub const PATH: &str = "pod_files.path";
    /// "Read the folder again".
    pub const AGAIN: &str = "pod_files.again";
    /// "Download the folder".
    pub const GET_FOLDER: &str = "pod_files.get_folder";
    /// "Download {name}".
    pub const GET: &str = "pod_files.get";
    /// "Send a file…".
    pub const SEND: &str = "pod_files.send";
    /// "Read the files".
    pub const ASK: &str = "pod_files.ask";
    /// "Kubetaro runs stat in the container, as kubectl exec does".
    pub const ASK_HOW: &str = "pod_files.ask_how";
    /// "Files of {container}".
    pub const LIST: &str = "pod_files.list";
    /// "Name".
    pub const COLUMN_NAME: &str = "pod_files.column.name";
    /// "Size".
    pub const COLUMN_SIZE: &str = "pod_files.column.size";
    /// "Modified".
    pub const COLUMN_MODIFIED: &str = "pod_files.column.modified";
    /// "Owner".
    pub const COLUMN_OWNER: &str = "pod_files.column.owner";
    /// "Rights".
    pub const COLUMN_RIGHTS: &str = "pod_files.column.rights";
    /// The unit of a size under 1 Ki: "B".
    pub const BYTES: &str = "pod_files.bytes";
    /// "Reading {path}…".
    pub const READING: &str = "pod_files.reading";
    /// "This folder is empty".
    pub const EMPTY: &str = "pod_files.empty";
    /// "{count} item".
    pub const COUNT: &str = "pod_files.count";
    /// "Only the first {count} items. Type a path to open the others".
    pub const MORE: &str = "pod_files.more";
    /// "A copy goes to Downloads, up to {size} and {count} files".
    pub const LIMIT: &str = "pod_files.limit";
    /// "This link leads nowhere".
    pub const LINK_NOWHERE: &str = "pod_files.link_nowhere";
    /// "Neither a file nor a folder: a device, a socket or a pipe".
    pub const SPECIAL: &str = "pod_files.special";
    /// "This name is not UTF-8: the app can neither open nor copy it".
    pub const INEXACT: &str = "pod_files.inexact";
    /// "Over {size}: too large for a copy".
    pub const OVER_LIMIT: &str = "pod_files.over_limit";
    /// "Copied whole, this folder would have no end".
    pub const KERNEL: &str = "pod_files.kernel";
    /// "This image has no tar: its files are copied one by one".
    pub const NO_TAR: &str = "pod_files.no_tar";
    /// "The account of the container cannot write in this folder".
    pub const READ_ONLY: &str = "pod_files.read_only";
    /// "A copy is already running".
    pub const BUSY: &str = "pod_files.busy";
    /// "This path is too long, or holds a character no path can hold".
    pub const BAD_PATH: &str = "pod_files.bad_path";
    /// "The app is not connected to the cluster".
    pub const END_OFFLINE: &str = "pod_files.end.offline";
    /// "This image has no shell".
    pub const END_NO_SHELL: &str = "pod_files.end.no_shell";
    /// "This image has no {program}, which the app needs here".
    pub const END_NO_TOOL: &str = "pod_files.end.no_tool";
    /// "This account cannot run a command in this container (403)".
    pub const END_FORBIDDEN: &str = "pod_files.end.forbidden";
    /// "{container} is not running now, or its Pod is gone".
    pub const END_NOT_RUNNING: &str = "pod_files.end.not_running";
    /// "The connection to the container was lost".
    pub const END_LOST: &str = "pod_files.end.lost";
    /// "The program was killed: {container} stopped, or had no memory left".
    pub const END_KILLED: &str = "pod_files.end.killed";
    /// "The cluster does not answer".
    pub const END_UNREACHABLE: &str = "pod_files.end.unreachable";
    /// "The cluster refused the command".
    pub const END_REFUSED: &str = "pod_files.end.refused";
    /// "The command could not start".
    pub const END_FAILED: &str = "pod_files.end.failed";
    /// "The cluster could not run the command (HTTP {status})".
    pub const END_FAILED_STATUS: &str = "pod_files.end.failed_status";
    /// "Nothing is there, or the account of the container cannot see it".
    pub const END_NOT_FOUND: &str = "pod_files.end.not_found";
    /// "This path is a file, not a folder".
    pub const END_NOT_A_FOLDER: &str = "pod_files.end.not_a_folder";
    /// "It is no longer a file".
    pub const END_NOT_A_FILE: &str = "pod_files.end.not_a_file";
    /// "The account of the container may not do this".
    pub const END_DENIED: &str = "pod_files.end.denied";
    /// "A file with this name came in the meantime: nothing was replaced".
    pub const END_TAKEN: &str = "pod_files.end.taken";
    /// "Over {size}: the copy stopped, nothing was kept".
    pub const END_TOO_LARGE: &str = "pod_files.end.too_large";
    /// "Over {count} files: the copy stopped, nothing was kept".
    pub const END_TOO_MANY: &str = "pod_files.end.too_many";
    /// "Less arrived than announced: nothing was kept".
    pub const END_INCOMPLETE: &str = "pod_files.end.incomplete";
    /// "The archive holds a path that leaves the chosen folder".
    pub const END_HOSTILE: &str = "pod_files.end.hostile";
    /// "The app cannot read what the container answered".
    pub const END_UNREADABLE: &str = "pod_files.end.unreadable";
    /// "The disk of this computer refused: {reason}".
    pub const END_DISK: &str = "pod_files.end.disk";
    /// "A command failed in the container".
    pub const END_PROGRAM: &str = "pod_files.end.program";
    /// "Downloading {name}".
    pub const COPY_GETS: &str = "pod_files.copy.gets";
    /// "Sending {name} to {container}".
    pub const COPY_SENDS: &str = "pod_files.copy.sends";
    /// "{moved} of {total}".
    pub const COPY_OF: &str = "pod_files.copy.of";
    /// "{moved} of about {total}".
    pub const COPY_ABOUT: &str = "pod_files.copy.about";
    /// "Stop".
    pub const COPY_STOP: &str = "pod_files.copy.stop";
    /// "Copy of {name} stopped: nothing was kept".
    pub const COPY_STOPPED: &str = "pod_files.copy.stopped";
    /// "{name} is in {place}".
    pub const COPY_GOT: &str = "pod_files.copy.got";
    /// "{count} file of {name} in {place}".
    pub const COPY_GOT_FOLDER: &str = "pod_files.copy.got_folder";
    /// "{name} is written in {container}".
    pub const COPY_SENT: &str = "pod_files.copy.sent";
    /// "{name} was not copied".
    pub const COPY_FAILED: &str = "pod_files.copy.failed";
    /// "Left out: {list}".
    pub const LEFT_OUT: &str = "pod_files.left.out";
    /// "{count} link that leads out of the folder".
    pub const LEFT_LINKS: &str = "pod_files.left.links";
    /// "{count} device, socket or pipe".
    pub const LEFT_SPECIAL: &str = "pod_files.left.special";
    /// "{count} name this disk cannot tell from another".
    pub const LEFT_NAMES: &str = "pod_files.left.names";
    /// "what the account of the container cannot read".
    pub const LEFT_UNREAD: &str = "pod_files.left.unread";
    /// "Local file".
    pub const SEND_SOURCE: &str = "pod_files.send.source";
    /// "Nothing has this name: the file will be created".
    pub const SEND_NEW: &str = "pod_files.send.new";
    /// "A file has this name: it will be replaced, and the old one lost".
    pub const SEND_REPLACES: &str = "pod_files.send.replaces";
    /// "What is written in a container is lost when its Pod restarts, except in a volume".
    pub const SEND_LOST: &str = "pod_files.send.lost";
    /// "Send".
    pub const SEND_SUBMIT: &str = "pod_files.send.submit";
    /// "The app cannot read this file, or it is not one".
    pub const PROBLEM_NOT_A_FILE: &str = "pod_files.problem.not_a_file";
    /// "The name of this file cannot be sent".
    pub const PROBLEM_NAME: &str = "pod_files.problem.name";
    /// "A folder of the container already has this name".
    pub const PROBLEM_FOLDER_THERE: &str = "pod_files.problem.folder_there";
    /// "The folder shown changed in the meantime. Choose the file again".
    pub const PROBLEM_MOVED: &str = "pod_files.problem.moved";
    /// "A copy of files is running and will stop".
    pub const CLOSES_COPY: &str = "pod_files.closes_copy";
    /// "Open the folder".
    pub const KEYS_OPEN: &str = "pod_files.keys.open";
    /// "Download the row".
    pub const KEYS_GET: &str = "pod_files.keys.get";
}

/// Every key of [`keys`].
pub const ALL_KEYS: &[&str] = &[
    keys::PARENT,
    keys::TYPE_PATH,
    keys::PATH,
    keys::AGAIN,
    keys::GET_FOLDER,
    keys::GET,
    keys::SEND,
    keys::ASK,
    keys::ASK_HOW,
    keys::LIST,
    keys::COLUMN_NAME,
    keys::COLUMN_SIZE,
    keys::COLUMN_MODIFIED,
    keys::COLUMN_OWNER,
    keys::COLUMN_RIGHTS,
    keys::BYTES,
    keys::READING,
    keys::EMPTY,
    keys::COUNT,
    keys::MORE,
    keys::LIMIT,
    keys::LINK_NOWHERE,
    keys::SPECIAL,
    keys::INEXACT,
    keys::OVER_LIMIT,
    keys::KERNEL,
    keys::NO_TAR,
    keys::READ_ONLY,
    keys::BUSY,
    keys::BAD_PATH,
    keys::END_OFFLINE,
    keys::END_NO_SHELL,
    keys::END_NO_TOOL,
    keys::END_FORBIDDEN,
    keys::END_NOT_RUNNING,
    keys::END_LOST,
    keys::END_KILLED,
    keys::END_UNREACHABLE,
    keys::END_REFUSED,
    keys::END_FAILED,
    keys::END_FAILED_STATUS,
    keys::END_NOT_FOUND,
    keys::END_NOT_A_FOLDER,
    keys::END_NOT_A_FILE,
    keys::END_DENIED,
    keys::END_TAKEN,
    keys::END_TOO_LARGE,
    keys::END_TOO_MANY,
    keys::END_INCOMPLETE,
    keys::END_HOSTILE,
    keys::END_UNREADABLE,
    keys::END_DISK,
    keys::END_PROGRAM,
    keys::COPY_GETS,
    keys::COPY_SENDS,
    keys::COPY_OF,
    keys::COPY_ABOUT,
    keys::COPY_STOP,
    keys::COPY_STOPPED,
    keys::COPY_GOT,
    keys::COPY_GOT_FOLDER,
    keys::COPY_SENT,
    keys::COPY_FAILED,
    keys::LEFT_OUT,
    keys::LEFT_LINKS,
    keys::LEFT_SPECIAL,
    keys::LEFT_NAMES,
    keys::LEFT_UNREAD,
    keys::SEND_SOURCE,
    keys::SEND_NEW,
    keys::SEND_REPLACES,
    keys::SEND_LOST,
    keys::SEND_SUBMIT,
    keys::PROBLEM_NOT_A_FILE,
    keys::PROBLEM_NAME,
    keys::PROBLEM_FOLDER_THERE,
    keys::PROBLEM_MOVED,
    keys::CLOSES_COPY,
    keys::KEYS_OPEN,
    keys::KEYS_GET,
];

/// The units of [`Catalog::file_size`] after the bytes, each 1 024 times the one before.
const UNITS: [&str; 4] = ["Ki", "Mi", "Gi", "Ti"];

impl Catalog {
    /// The size of a file, in the units the memory is written in and `ls -h` counts in:
    /// "812 o", "1,5 Ki", "12 Mi".
    pub fn file_size(&self, bytes: u64) -> String {
        if bytes < 1_024 {
            return format!("{}\u{a0}{}", self.count(bytes), self.text(keys::BYTES));
        }
        let mut value = bytes as f64 / 1_024.0;
        let mut unit = 0;
        // 1 023.6 would be written "1 024".
        while value >= 1_023.5 && unit + 1 < UNITS.len() {
            value /= 1_024.0;
            unit += 1;
        }
        let number = if value < 9.95 {
            self.percent_number(value)
        } else {
            self.count(value.round() as u64)
        };
        format!("{number}\u{a0}{}", UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use crate::{Catalog, Locale};

    #[test]
    fn a_size_is_written_in_the_unit_that_keeps_it_short() {
        let french = Catalog::french_utc();
        for (bytes, text) in [
            (0, "0\u{a0}o"),
            (1_023, "1\u{a0}023\u{a0}o"),
            (1_024, "1\u{a0}Ki"),
            (1_536, "1,5\u{a0}Ki"),
            (10_240, "10\u{a0}Ki"),
            (1_048_575, "1\u{a0}Mi"),
            (5 * 1_024 * 1_024 * 1_024, "5\u{a0}Gi"),
        ] {
            assert_eq!(french.file_size(bytes), text, "{bytes}");
        }
        let english = french.with_locale(Locale::En);
        assert_eq!(english.file_size(1_536), "1.5\u{a0}Ki");
    }
}
