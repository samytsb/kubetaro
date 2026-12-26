//! The files of a container: the list of one folder, and the copy of one file or of one
//! folder, as `kubectl cp` does and without it.
//!
//! # The requests
//!
//! One `pods/exec` for each list and each copy ([`crate::exec_stream::command`]), without a
//! terminal, closed when it ends. The program is `sh` with a script of the app
//! ([`scripts`]); the paths and the names are its arguments. The list needs `stat`, a file
//! needs `cat`, a folder needs `tar`, and sending needs `head`, `wc`, `chmod` and `mv`: an
//! image without them says so ([`FilesEnd::NoTool`], or [`ShellEnd::NoProgram`] without `sh`).
//!
//! # What is kept
//!
//! A list stays in memory. A copy goes from the connection to the disk through a few
//! messages, on a thread of its own ([`save`]); dropping its future stops it, and what it had
//! written is removed. No name, no path and no byte goes to a log or to an error text; the
//! one text kept from the container is what a program that failed wrote, for the screen.

mod listing;
mod save;
mod scripts;
mod tar;

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use kd_api::pod_files::{CopyDone, CopyKind, FilesEnd, Folder, MAX_LISTED, SendFacts, last_name};
use kd_api::pod_shell::ShellEnd;
use kd_api::text::display_safe;
use tokio::sync::{mpsc, oneshot};
use tungstenite::handshake::client::generate_key;

use self::save::{Limits, Saver};
use crate::exec_stream::command::{CommandEnd, CommandRequest, run};
use crate::live::ApiTransport;

#[cfg(any(test, feature = "testkit"))]
pub use tar::build as archive;

/// How long a folder may take to be listed.
const LIST_DEADLINE: Duration = Duration::from_secs(30);

/// The most bytes read of a list: far more than [`MAX_LISTED`] entries take.
const MAX_LIST_BYTES: usize = 8 * 1024 * 1024;

/// How many messages wait between the connection and the disk.
const MESSAGES_IN_FLIGHT: usize = 16;

/// The bytes read at once from a file to send.
const SEND_BYTES: usize = 32 * 1024;

/// Longest text of a program kept, in characters (then "…").
const MAX_MESSAGE_CHARS: usize = 300;

/// A container.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// The namespace.
    pub namespace: String,
    /// The Pod.
    pub pod: String,
    /// The container.
    pub container: String,
}

impl Place {
    fn command(&self, script: &str, arguments: &[&str], stdin: bool) -> CommandRequest {
        CommandRequest {
            namespace: self.namespace.clone(),
            pod: self.pod.clone(),
            container: self.container.clone(),
            command: scripts::command(script, arguments),
            stdin,
        }
    }
}

/// How far a copy is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    /// The bytes moved.
    pub moved: u64,
    /// The bytes to move, when they are known.
    pub total: Option<u64>,
}

/// Told, from another thread, how far a copy is: often.
pub type Told = Arc<dyn Fn(Progress) + Send + Sync>;

/// Lists the folder `path` of `place`.
pub async fn list(
    transport: &dyn ApiTransport,
    place: &Place,
    path: &str,
) -> Result<Folder, FilesEnd> {
    let most = MAX_LISTED.to_string();
    let request = place.command(scripts::LIST, &[path, &most], false);
    let (output, mut written) = mpsc::channel::<Bytes>(MESSAGES_IN_FLIGHT);
    // It owns `written`: once it ends, nobody reads any more and the program is left.
    let collect = async move {
        let mut listing = Vec::new();
        while let Some(bytes) = written.recv().await {
            if listing.len() + bytes.len() > MAX_LIST_BYTES {
                return Err(FilesEnd::Unreadable);
            }
            listing.extend_from_slice(&bytes);
        }
        Ok(listing)
    };
    let both = async { tokio::join!(run(transport, &request, None, output), collect) };
    let (end, listing) = tokio::time::timeout(LIST_DEADLINE, both)
        .await
        .map_err(|_| FilesEnd::Cluster(ShellEnd::Unreachable))?;
    let listing = listing?;
    succeeded(end, "stat", FilesEnd::NotAFolder)?;
    listing::read(&listing).ok_or(FilesEnd::Unreadable)
}

/// Copies the file or the folder `path` of `place` in the folder `into` of this computer,
/// under a name that is free there. `told` hears how far it is.
pub async fn download(
    transport: &dyn ApiTransport,
    place: &Place,
    path: &str,
    kind: CopyKind,
    into: PathBuf,
    told: Told,
) -> Result<CopyDone, FilesEnd> {
    download_within(transport, place, path, kind, into, told, Limits::default()).await
}

async fn download_within(
    transport: &dyn ApiTransport,
    place: &Place,
    path: &str,
    kind: CopyKind,
    into: PathBuf,
    told: Told,
    limits: Limits,
) -> Result<CopyDone, FilesEnd> {
    let folder = kind == CopyKind::Folder;
    let (script, tool, other) = if folder {
        (scripts::READ_FOLDER, "tar", FilesEnd::NotAFolder)
    } else {
        (scripts::READ_FILE, "stat", FilesEnd::NotAFile)
    };
    let request = place.command(script, &[path], false);
    let name = last_name(path).unwrap_or_default().to_string();
    let (output, mut written) = mpsc::channel::<Bytes>(MESSAGES_IN_FLIGHT);
    let (verdict, ended) = oneshot::channel::<bool>();
    // The disk may be slow: it has a thread, and the watches of the app go on.
    let saving = tokio::task::spawn_blocking(move || {
        // Nothing is made on the disk before the container answers.
        let Some(first) = written.blocking_recv() else {
            // A script that refused wrote nothing: its exit code says why.
            return Err(FilesEnd::Incomplete);
        };
        let mut saver = Saver::new(&into, &name, folder, limits)?;
        let mut next = Some(first);
        while let Some(bytes) = next {
            if let Err(end) = saver.write(&bytes) {
                saver.discard();
                return Err(end);
            }
            told(Progress {
                moved: saver.moved(),
                total: saver.total(),
            });
            next = written.blocking_recv();
        }
        // The program is the one that knows whether this is all. No verdict: the copy was
        // stopped.
        match ended.blocking_recv() {
            Ok(complained) => saver.finish(complained),
            Err(_) => {
                saver.discard();
                Err(FilesEnd::Incomplete)
            }
        }
    });
    let end = run(transport, &request, None, output).await;
    // `tar` ends with an error when it could not read everything: the archive is whole all
    // the same when its end is there, and the copy says so.
    let judged = match end {
        Ok(CommandEnd { code, .. }) if code != 0 && folder && !is_ours(code) => Ok(true),
        end => succeeded(end, tool, other).map(|()| false),
    };
    let refused = match judged {
        Ok(complained) => {
            let _ = verdict.send(complained);
            None
        }
        Err(end) => {
            drop(verdict);
            Some(end)
        }
    };
    let saved = saving.await.unwrap_or_else(|_| Err(disk_thread_stopped()));
    match (saved, refused) {
        (Ok(done), None) => Ok(done),
        // The disk, or the archive, stopped the copy: the connection was then dropped.
        (Err(end), None) => Err(end),
        (Err(FilesEnd::Incomplete), Some(refused)) => Err(refused),
        (Err(end), Some(_)) => Err(end),
        (Ok(_), Some(refused)) => Err(refused),
    }
}

/// Writes the file `facts` of this computer in `place`. It takes its name there at the end
/// only: a copy that stops leaves what was there.
pub async fn send(
    transport: &dyn ApiTransport,
    place: &Place,
    facts: &SendFacts,
    told: Told,
) -> Result<CopyDone, FilesEnd> {
    let (folder, name) = facts
        .path
        .rsplit_once('/')
        .filter(|(_, name)| !name.is_empty())
        .ok_or(FilesEnd::NotAFile)?;
    let folder = if folder.is_empty() { "/" } else { folder };
    let source = facts.source.clone();
    let size = facts.size;
    let mode = tokio::task::spawn_blocking(move || check_source(&source, size))
        .await
        .unwrap_or_else(|_| Err(disk_thread_stopped()))?;
    let length = facts.size.to_string();
    let how = if facts.replaces { "replace" } else { "new" };
    let request = place.command(
        scripts::WRITE_FILE,
        &[folder, name, &length, mode, how, &word()],
        true,
    );
    let (bytes, input) = mpsc::channel::<Vec<u8>>(MESSAGES_IN_FLIGHT);
    let source = facts.source.clone();
    let reading = tokio::task::spawn_blocking(move || read_source(&source, size, &bytes, &told));
    // The script writes nothing on its output.
    let (output, _written) = mpsc::channel::<Bytes>(1);
    let running = run(transport, &request, Some(input), output);
    tokio::pin!(running);
    tokio::pin!(reading);
    let end = tokio::select! {
        end = &mut running => end,
        read = &mut reading => {
            // The file changed under the app: the connection is dropped, and the script
            // removes what it had.
            read.unwrap_or_else(|_| Err(disk_thread_stopped()))?;
            running.await
        }
    };
    succeeded(end, "head", FilesEnd::NotAFile)?;
    Ok(CopyDone {
        files: 1,
        ..CopyDone::default()
    })
}

/// A word nobody can guess, for the name of a file that is not whole yet.
fn word() -> String {
    generate_key()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(12)
        .collect()
}

/// Checks that `source` is still the file the popup showed; returns its rights in the
/// container when its name is new there: a program stays one.
fn check_source(source: &Path, size: u64) -> Result<&'static str, FilesEnd> {
    let found = std::fs::metadata(source).map_err(|error| save::disk(&error))?;
    if !found.is_file() || found.len() != size {
        return Err(FilesEnd::Incomplete);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if found.permissions().mode() & 0o111 != 0 {
            return Ok("755");
        }
    }
    Ok("644")
}

/// Reads the `size` bytes of `source` for the program of the container.
fn read_source(
    source: &Path,
    size: u64,
    bytes: &mpsc::Sender<Vec<u8>>,
    told: &Told,
) -> Result<(), FilesEnd> {
    let mut file = std::fs::File::open(source).map_err(|error| save::disk(&error))?;
    let mut moved = 0;
    while moved < size {
        let most = usize::try_from(size - moved).map_or(SEND_BYTES, |left| left.min(SEND_BYTES));
        let mut piece = vec![0; most];
        let length = file.read(&mut piece).map_err(|error| save::disk(&error))?;
        if length == 0 {
            return Err(FilesEnd::Incomplete);
        }
        piece.truncate(length);
        if bytes.blocking_send(piece).is_err() {
            // The program ended first: its end says why.
            return Ok(());
        }
        moved += length as u64;
        told(Progress {
            moved,
            total: Some(size),
        });
    }
    Ok(())
}

/// Whether `code` is one that the scripts of the app give.
fn is_ours(code: i32) -> bool {
    (scripts::NOT_FOUND..=scripts::SHORT).contains(&code)
}

/// Nothing when the script did its work, else why it did not. `tool`: the program whose
/// absence it checks; `other`: what the path should not have been.
fn succeeded(
    end: Result<CommandEnd, ShellEnd>,
    tool: &'static str,
    other: FilesEnd,
) -> Result<(), FilesEnd> {
    let CommandEnd { code, errors } = end.map_err(FilesEnd::Cluster)?;
    Err(match code {
        0 => return Ok(()),
        scripts::NOT_FOUND => FilesEnd::NotFound,
        scripts::OTHER_KIND => other,
        scripts::DENIED => FilesEnd::Denied,
        scripts::NO_TOOL => FilesEnd::NoTool { name: tool },
        scripts::TAKEN => FilesEnd::Taken,
        scripts::SHORT => FilesEnd::Incomplete,
        _ => FilesEnd::Program {
            message: clean(&errors),
        },
    })
}

/// What a program wrote, safe to show, on one line and not too long.
fn clean(errors: &[u8]) -> String {
    let text = String::from_utf8_lossy(errors);
    let line = text.lines().find(|line| !line.trim().is_empty());
    let safe = display_safe(line.unwrap_or_default().trim()).into_owned();
    match safe.char_indices().nth(MAX_MESSAGE_CHARS) {
        Some((end, _)) => format!("{}…", &safe[..end]),
        None => safe,
    }
}

/// The thread of the disk stopped before its answer.
fn disk_thread_stopped() -> FilesEnd {
    FilesEnd::Disk {
        reason: String::new(),
    }
}

#[cfg(test)]
mod tests;
