//! A program that runs in a container without a terminal, from its start to its end: what it
//! writes, and its exit code. The files of a container are listed and copied with it
//! ([`crate::pod_files`]).
//!
//! The request is the one of a shell without `tty`, with `stderr`, and with one `command` for
//! the program and for each of its arguments: `command=cat&command=--&command=%2Fetc%2Fhosts`.
//! No shell line is ever made of them.
//!
//! The output waits for who reads it: while its channel is full nothing more is read from the
//! connection, so a slow disk slows the container down and the memory of the app holds a few
//! messages. Dropping the future drops the connection, and the cluster ends the program.

use std::collections::VecDeque;

use bytes::{Buf, Bytes, BytesMut};
use kd_api::pod_shell::ShellEnd;
use tokio::io::AsyncReadExt;
use tokio::sync::mpsc;
use tokio::time::{Instant, MissedTickBehavior};

use super::protocol::{self, FromServer, Status};
use super::socket::Received;
use super::{
    ExecStream, MAX_STDIN_BYTES, MAX_WAITING_BYTES, PING_INTERVAL, READ_BYTES, SILENCE_LIMIT,
    encode, ended, write_some,
};
use crate::live::ApiTransport;

/// The most bytes kept of what a program writes on its error output: the first ones.
const MAX_ERROR_BYTES: usize = 4 * 1024;

/// What to run, and where.
#[derive(Clone, PartialEq, Eq)]
pub struct CommandRequest {
    /// The namespace.
    pub namespace: String,
    /// The Pod.
    pub pod: String,
    /// The container.
    pub container: String,
    /// The program, then its arguments: each one is given to it as it is.
    pub command: Vec<String>,
    /// Whether the program reads bytes from the app.
    pub stdin: bool,
}

impl std::fmt::Debug for CommandRequest {
    /// Never the arguments: they are paths of a container.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "CommandRequest({} words)", self.command.len())
    }
}

impl CommandRequest {
    /// The path and the query of the request.
    fn path(&self) -> String {
        let mut path = format!(
            "/api/v1/namespaces/{}/pods/{}/exec?container={}",
            encode(&self.namespace),
            encode(&self.pod),
            encode(&self.container),
        );
        for word in &self.command {
            path.push_str("&command=");
            path.push_str(&encode(word));
        }
        if self.stdin {
            path.push_str("&stdin=true");
        }
        path.push_str("&stdout=true&stderr=true");
        path
    }
}

/// How a program that ran ended.
#[derive(Clone, PartialEq, Eq)]
pub struct CommandEnd {
    /// Its exit code.
    pub code: i32,
    /// The start of what it wrote on its error output.
    pub errors: Vec<u8>,
}

impl std::fmt::Debug for CommandEnd {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "CommandEnd({})", self.code)
    }
}

/// Runs `request` to its end: what comes from `input` goes to the program, what it writes to
/// `output`. An error is a program that never ran, or whose end is not known. When nobody
/// reads `output` any more, the program is left to the cluster and the answer is
/// [`ShellEnd::ConnectionLost`]: who stopped reading knows why.
pub async fn run(
    transport: &dyn ApiTransport,
    request: &CommandRequest,
    mut input: Option<mpsc::Receiver<Vec<u8>>>,
    output: mpsc::Sender<Bytes>,
) -> Result<CommandEnd, ShellEnd> {
    let ExecStream {
        connection,
        mut socket,
    } = ExecStream::open_path(transport, &request.path()).await?;
    let (mut reader, mut writer) = tokio::io::split(connection);
    let mut waiting = BytesMut::new();
    let mut flushed = true;
    let mut writes = true;
    // What the program wrote and `output` has no room for yet.
    let mut unread: VecDeque<Bytes> = VecDeque::new();
    let mut errors = Vec::new();
    let mut status: Option<Status> = None;
    let mut heard = Instant::now();
    let mut pings = tokio::time::interval_at(heard + PING_INTERVAL, PING_INTERVAL);
    pings.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut buffer = vec![0; READ_BYTES];
    loop {
        // The last word of the server comes after the whole output.
        if unread.is_empty()
            && let Some(status) = status.take()
        {
            return match ended(Some(status), false) {
                ShellEnd::Exited { code } => Ok(CommandEnd { code, errors }),
                end => Err(end),
            };
        }
        tokio::select! {
            read = reader.read(&mut buffer), if unread.is_empty() => match read {
                Ok(0) | Err(_) => return Err(ShellEnd::ConnectionLost),
                Ok(length) => {
                    heard = Instant::now();
                    socket.received(&buffer[..length]);
                    loop {
                        let message = match socket.next() {
                            Received::Message(message) => message,
                            Received::Nothing => break,
                            Received::Closed if status.is_some() => break,
                            Received::Closed => return Err(ShellEnd::ConnectionLost),
                        };
                        let on_errors = message.first() == Some(&protocol::STDERR);
                        match protocol::read(&message) {
                            Some(FromServer::Output(bytes)) if on_errors => {
                                let room = MAX_ERROR_BYTES.saturating_sub(errors.len());
                                errors.extend_from_slice(&bytes[..bytes.len().min(room)]);
                            }
                            Some(FromServer::Output(_)) => unread.push_back(message.slice(1..)),
                            Some(FromServer::Ended(said)) => {
                                status = Some(said);
                                break;
                            }
                            None => {}
                        }
                    }
                    // A program that writes without end must not keep the thread.
                    tokio::task::yield_now().await;
                }
            },
            room = output.reserve(), if !unread.is_empty() => match room {
                Ok(room) => {
                    // The disk is what is slow here, not the server.
                    heard = Instant::now();
                    if let Some(bytes) = unread.pop_front() {
                        room.send(bytes);
                    }
                }
                Err(_) => return Err(ShellEnd::ConnectionLost),
            },
            written = write_some(&mut writer, &waiting), if writes && !flushed => match written {
                Ok(0) => flushed = true,
                Ok(length) => waiting.advance(length),
                // The connection may still hold the last word of the server.
                Err(_) => writes = false,
            },
            bytes = next(&mut input), if input.is_some() && waiting.len() < MAX_WAITING_BYTES => {
                match bytes {
                    Some(bytes) => {
                        for part in bytes.chunks(MAX_STDIN_BYTES) {
                            socket.send(protocol::stdin(part));
                        }
                    }
                    // The program knows how much it reads: nothing says the end.
                    None => input = None,
                }
            }
            _ = pings.tick() => {
                if heard.elapsed() >= SILENCE_LIMIT {
                    return Err(ShellEnd::ConnectionLost);
                }
                socket.ping();
            }
        }
        let more = socket.take_outgoing();
        if writes && !more.is_empty() {
            waiting.extend_from_slice(&more);
            flushed = false;
        }
    }
}

/// The next bytes for the program.
async fn next(input: &mut Option<mpsc::Receiver<Vec<u8>>>) -> Option<Vec<u8>> {
    match input {
        Some(input) => input.recv().await,
        None => std::future::pending().await,
    }
}
