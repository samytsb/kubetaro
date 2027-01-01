//! The handles a UI keeps on a running host, and the status it reads.
//!
//! # Threads
//!
//! [`crate::LiveHost::start`] spawns two threads: `kd-engine` owns the kd-core engine
//! and the [`HostStatus`], `kd-io` does the I/O of the context (see [`crate::live`]).
//! The engine thread loops on the system clock: apply the waiting watch deltas, tick the
//! engine (which publishes views, chains and events at its own pace), update the
//! [`HostStatus`], then wait for UI commands until the next tick (every
//! [`crate::LiveConfig::tick_ms`], 16 ms by default). Commands are handled as soon as
//! they arrive; their effect is published at the next tick.
//!
//! The UI thread never blocks on the engine:
//! - views are read with [`ViewCell::load`](kd_api::ViewCell::load) (lock-free, an `Arc`
//!   to keep for the frame);
//! - events are read with [`EventReceiver::try_recv`] or [`EventReceiver::drain`];
//! - commands are sent with [`CommandSender::send`] (unbounded, never blocks);
//! - the status is a copy taken under a short lock ([`crate::LiveHost::status`]).
//!
//! A [`crate::NoContextHost`] (before a pick) gives the same handles, empty: no thread
//! runs, and every command is refused with [`HostError::Stopped`].
//!
//! # Waking the UI
//!
//! Give a waker to [`crate::LiveHost::start_with_waker`]: the engine thread calls it
//! after a tick that published a view, left events in the channel or changed the status
//! (at most once per tick, so at most about 60 times per second). The waker must be cheap
//! and must not block: typically it sends on a channel the UI event loop awaits, or asks
//! the UI framework for a redraw. It must not own the host: dropping the host from the
//! engine thread would make that thread wait for itself. Without a waker, poll once per
//! frame.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender};
use kd_api::view::TableSnapshot;
use kd_api::{
    Code, Command, CommandMessage, ConnectionStatus, EventMessage, Freshness, Generation, Kind,
    UnixMillis,
};

/// Gives a host that reads for a page `forget`: another user signed in, and nothing of what the
/// one before read stays. The number of its last request stays, so that an answer still on its
/// way is never taken for one of the new user.
macro_rules! forgets {
    ($host:ty) => {
        impl $host {
            pub(crate) fn forget(&mut self) {
                *self = Self {
                    last_id: self.last_id,
                    ..Self::default()
                };
            }
        }
    };
}
pub(crate) use forgets;

/// A callback the engine thread calls when the UI has something new to show.
pub type Waker = Arc<dyn Fn() + Send + Sync>;

/// What the host is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HostPhase {
    /// Initial lists are still streaming in.
    #[default]
    Loading,
    /// Every initial list is done: the watches follow the changes.
    Live,
    /// The engine thread stopped.
    Stopped,
    /// No context is open yet ([`crate::live::NoContextHost`]): the picker at launch,
    /// "Not connected". Nothing runs.
    NoContext,
}

/// Progress of one initial list, for the "12 000 / ~50 000" header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListProgress {
    /// The listed kind.
    pub kind: Kind,
    /// Namespace of a per-namespace watch, `None` for a cluster-wide one.
    pub namespace: Option<String>,
    /// Objects received so far.
    pub received: usize,
    /// Objects the list is expected to hold: what the cache held for this scope when
    /// the list started, at least what was received (`received` once it is done).
    pub expected: usize,
    /// The list completed: its scope is live.
    pub done: bool,
}

/// A copy of the host state, for the main bar, the sidebar foot and benches.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HostStatus {
    /// Increases each time any other field than `now` changes.
    pub status_gen: u64,
    /// Host clock time of the last tick.
    pub now: UnixMillis,
    /// What the host is doing.
    pub phase: HostPhase,
    /// One entry per initial list, in the order they are sent.
    pub lists: Vec<ListProgress>,
    /// How many times the engine found the event channel full (it then merges view
    /// notifications into `Resync` events, never dropping a conclusion).
    pub channel_overflows: u64,
    /// The connection to the context, filled by the live host ([`crate::live::LiveHost`]);
    /// [`ConnectionStatus::default`] (offline, no context) before a pick.
    pub connection: ConnectionStatus,
    /// Objects held per kind (main bar "n objets surveillés", diagnostic report).
    pub objects: Vec<KindCount>,
    /// Freshness of each watched (kind, namespace), for the freshness header and badges.
    pub scopes: Vec<ScopeState>,
    /// The last [`MAX_RECENT_ERRORS`] watch and connection errors, oldest first (code
    /// and kind only, diagnostic report).
    pub errors: Vec<RecentError>,
    /// The port-forwards of this host, newest first (at most
    /// [`kd_api::port_forward::MAX_FORWARDS`]); empty in a new host.
    pub forwards: Vec<kd_api::port_forward::PortForward>,
    /// The port-forwards used before in this context, those that run included: the
    /// pinned ones first, then the one used last first.
    pub saved_forwards: Vec<kd_api::port_forward::SavedForward>,
}

/// How many errors [`HostStatus::errors`] keeps.
pub const MAX_RECENT_ERRORS: usize = 50;

/// The number of objects of one kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KindCount {
    /// The kind.
    pub kind: Kind,
    /// Decoded objects held.
    pub objects: usize,
    /// Objects that did not decode ("n non décodés").
    pub undecoded: usize,
}

/// The freshness of one watched scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopeState {
    /// The kind.
    pub kind: Kind,
    /// The namespace of a per-namespace watch, `None` for a cluster-wide one.
    pub namespace: Option<String>,
    /// Its freshness.
    pub freshness: Freshness,
}

/// One error of a watch or of the connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentError {
    /// When it was seen (host clock).
    pub at: UnixMillis,
    /// The code.
    pub code: Code,
    /// The kind of the watch, `None` for a connection error.
    pub kind: Option<Kind>,
    /// The namespace of a per-namespace watch.
    pub namespace: Option<String>,
}

impl HostStatus {
    /// The number of decoded objects of `kind`.
    pub fn object_count(&self, kind: Kind) -> usize {
        self.objects
            .iter()
            .find(|count| count.kind == kind)
            .map_or(0, |count| count.objects)
    }

    /// The freshness of the watch of `kind` in `namespace` (`None`: cluster-wide), if
    /// it was seen.
    pub fn freshness(&self, kind: Kind, namespace: Option<&str>) -> Option<&Freshness> {
        self.scopes
            .iter()
            .find(|scope| scope.kind == kind && scope.namespace.as_deref() == namespace)
            .map(|scope| &scope.freshness)
    }
}

/// A failure of the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostError {
    /// The engine could not start (not even a memory store could be opened).
    EngineFailed {
        /// What failed (a `store.*` code).
        code: Code,
    },
    /// The engine thread could not be spawned.
    SpawnFailed,
    /// The engine thread panicked.
    EnginePanicked,
    /// The host is stopped: the command was not delivered.
    Stopped,
}

impl fmt::Display for HostError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HostError::EngineFailed { code } => write!(formatter, "the engine failed: {code}"),
            HostError::SpawnFailed => formatter.write_str("cannot spawn the engine thread"),
            HostError::EnginePanicked => formatter.write_str("the engine thread panicked"),
            HostError::Stopped => formatter.write_str("the host is stopped"),
        }
    }
}

impl std::error::Error for HostError {}

impl HostError {
    /// The catalog key of the sentence a UI shows for this error
    /// (`kd_catalog::keys::HOST_ERROR_*`). The [`Display`](fmt::Display) text is English
    /// and meant for logs only.
    pub fn catalog_key(&self) -> &'static str {
        match self {
            HostError::EngineFailed { .. } => "host_error.engine_failed",
            HostError::SpawnFailed => "host_error.spawn_failed",
            HostError::EnginePanicked => "host_error.engine_panicked",
            HostError::Stopped => "host_error.stopped",
        }
    }

    /// The code of the failure, when there is one: render it with
    /// `kd_catalog::Catalog::message` for the detail line.
    pub fn code(&self) -> Option<Code> {
        match self {
            HostError::EngineFailed { code } => Some(*code),
            _ => None,
        }
    }
}

/// What the UI side sends to the engine thread.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum HostCommand {
    /// A UI command for the engine.
    Ui(CommandMessage),
    /// Stop the engine thread.
    Shutdown,
}

/// Sends commands to the engine thread. Cheap to clone; never blocks.
#[derive(Debug, Clone)]
pub struct CommandSender {
    pub(crate) control: Sender<HostCommand>,
}

impl CommandSender {
    /// Sends a command tagged with the generation of the view the UI shows (use
    /// [`generation_of`] on the snapshot). A command for a context or a view the engine
    /// does not know is ignored by the engine.
    pub fn send(&self, generation: Generation, command: Command) -> Result<(), HostError> {
        let message = CommandMessage {
            generation,
            body: command,
        };
        self.control
            .send(HostCommand::Ui(message))
            .map_err(|_| HostError::Stopped)
    }
}

/// Receives the events of the engine (bounded channel; on overflow the engine merges
/// view notifications into `Resync`, so a slow reader never shows stale data as live).
///
/// Cheap to clone, but every event goes to one reader only: keep a single reader.
#[derive(Debug, Clone)]
pub struct EventReceiver {
    pub(crate) events: Receiver<EventMessage>,
}

impl EventReceiver {
    /// The next event, if one is waiting. Never blocks.
    pub fn try_recv(&self) -> Option<EventMessage> {
        self.events.try_recv().ok()
    }

    /// Every waiting event, oldest first. Never blocks.
    pub fn drain(&self) -> Vec<EventMessage> {
        self.events.try_iter().collect()
    }

    /// The next event, waiting at most `timeout` (tests and background readers only;
    /// never call it on a UI thread).
    pub fn recv_timeout(&self, timeout: Duration) -> Option<EventMessage> {
        self.events.recv_timeout(timeout).ok()
    }

    /// Number of waiting events.
    pub fn len(&self) -> usize {
        self.events.len()
    }

    /// Whether no event is waiting.
    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }
}

/// The generation to send with a command about the view `snapshot`.
pub fn generation_of<R>(snapshot: &TableSnapshot<R>) -> Generation {
    Generation {
        context_gen: snapshot.context_gen,
        view_gen: snapshot.view_gen,
    }
}
