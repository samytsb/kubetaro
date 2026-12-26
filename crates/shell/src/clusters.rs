//! The page "All my clusters" (`docs/behaviour.md`, Z1 to Z12): each cluster the user put there
//! is read once, on a click, over a connection of its own that closes right after.
//!
//! It lives beside the live host, not in it: a pick of another context starts another host, and
//! what was read of the clusters must still be there. Nothing runs before the first click: no
//! thread, no plugin, no request. Then one thread of its own reads
//! ([`crate::live_runtime::clusters_io`]):
//! - **one approval or one login at a time**, and [`MAX_AT_ONCE`] clusters read at a time;
//! - a cluster that cannot be reached says why, and stops nothing else;
//! - what was read stays in memory until the app quits. Nothing of it is written to the disk or
//!   to the log.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;

use kd_api::UnixMillis;
use kd_api::clusters::ClusterReading;
use kd_api::connection::{ConnectionFailure, ConnectionState, PluginApprovalRequest};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use crate::live::LiveConfig;

/// The clusters read at the same time.
pub const MAX_AT_ONCE: usize = 2;

/// Where a cluster of the page stands.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ClusterState {
    /// What is being done.
    pub step: ClusterStep,
    /// What the last reading that came to its end says. It stays when a later one fails.
    pub reading: Option<ClusterReading>,
    /// The user of that reading.
    pub user: Option<String>,
}

/// What is being done for a cluster.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ClusterStep {
    /// Nothing.
    #[default]
    Rest,
    /// Others come first.
    Waiting {
        /// It runs a plugin for its credentials, and another cluster does now.
        sign_in: bool,
    },
    /// Its exec plugin waits for the approval of the user.
    Approval(PluginApprovalRequest),
    /// Its credentials are being obtained ([`ConnectionState::Connecting`], or
    /// [`ConnectionState::Interactive`] for a login).
    Connecting(ConnectionState),
    /// It answered, and is being read.
    Reading,
    /// It could not be read.
    Failed {
        /// When.
        at: UnixMillis,
        /// Why.
        failure: ConnectionFailure,
    },
}

impl ClusterStep {
    /// Something is under way, that [`ClusterReadings::skip`] ends.
    pub fn is_busy(&self) -> bool {
        !matches!(self, ClusterStep::Rest | ClusterStep::Failed { .. })
    }
}

/// The clusters that were read, or that are being read, by context.
pub type ClusterStates = Arc<BTreeMap<String, ClusterState>>;

/// What the page asks of the thread.
pub(crate) enum Order {
    /// Read these contexts once.
    Read {
        config: Box<LiveConfig>,
        contexts: Vec<String>,
    },
    /// The exec plugin of this fingerprint may run.
    Approve(String),
    /// Do not read this context: its plugin stops, and its connection closes.
    Skip(String),
    /// The same for all of them.
    Stop,
    /// Forget every other context.
    Keep(Vec<String>),
}

/// The states, and who is told when they change.
pub(crate) struct Shared {
    states: Mutex<ClusterStates>,
    tell: Box<dyn Fn() + Send + Sync>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, ClusterStates> {
        self.states.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Changes the states, then says so.
    pub(crate) fn change(&self, change: impl FnOnce(&mut BTreeMap<String, ClusterState>)) {
        change(Arc::make_mut(&mut self.lock()));
        (self.tell)();
    }
}

/// What the thread runs until nobody can ask anything more.
type Run = Arc<dyn Fn(UnboundedReceiver<Order>, Arc<Shared>) + Send + Sync>;

/// The thread, once it runs.
struct Running {
    orders: UnboundedSender<Order>,
    thread: JoinHandle<()>,
}

/// The readings of the clusters of the page. Clones share them.
#[derive(Clone)]
pub struct ClusterReadings {
    shared: Arc<Shared>,
    run: Run,
    running: Arc<Mutex<Option<Running>>>,
}

impl fmt::Debug for ClusterReadings {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ClusterReadings")
            .field("clusters", &self.shared.lock().len())
            .finish_non_exhaustive()
    }
}

impl ClusterReadings {
    /// Nothing runs yet. `tell` is called when [`ClusterReadings::states`] changed, on the
    /// thread that reads or on the one of a click.
    pub fn new(tell: impl Fn() + Send + Sync + 'static) -> ClusterReadings {
        ClusterReadings::over(tell, Arc::new(crate::live_runtime::clusters_io::run))
    }

    /// The same, read by `run`.
    pub(crate) fn over(tell: impl Fn() + Send + Sync + 'static, run: Run) -> ClusterReadings {
        ClusterReadings {
            shared: Arc::new(Shared {
                states: Mutex::default(),
                tell: Box::new(tell),
            }),
            run,
            running: Arc::default(),
        }
    }

    /// Where the clusters stand.
    pub fn states(&self) -> ClusterStates {
        Arc::clone(&self.shared.lock())
    }

    /// Reads each of `contexts` once, with the kubeconfig files, the plugin folders and the
    /// approvals of `config`. The ones that are being read already are left alone.
    pub fn read(&self, mut config: LiveConfig, contexts: Vec<String>) {
        // The folders the user added are searched too, as for a live host.
        config.settings.extra_path = config.plugin_extra_path();
        let mut running = self.lock();
        if running.is_none() {
            let (orders, asked) = unbounded_channel();
            let (run, shared) = (Arc::clone(&self.run), Arc::clone(&self.shared));
            let spawned = std::thread::Builder::new()
                .name("kd-clusters".to_string())
                .spawn(move || run(asked, shared));
            match spawned {
                Ok(thread) => *running = Some(Running { orders, thread }),
                Err(error) => {
                    tracing::warn!(%error, "no thread to read the clusters");
                    return;
                }
            }
        }
        drop(running);
        // Said at once: a click shows on its row before the thread took it.
        self.shared.change(|states| {
            for name in &contexts {
                let step = &mut states.entry(name.clone()).or_default().step;
                if !step.is_busy() {
                    *step = ClusterStep::Waiting { sign_in: false };
                }
            }
        });
        self.order(Order::Read {
            config: Box::new(config),
            contexts,
        });
    }

    /// The exec plugin that waits may run: `fingerprint` is the one of its request.
    pub fn approve(&self, fingerprint: String) {
        self.order(Order::Approve(fingerprint));
    }

    /// Goes on without `context`: what was read of it before stays.
    pub fn skip(&self, context: String) {
        self.order(Order::Skip(context));
    }

    /// Stops all that is being read.
    pub fn stop(&self) {
        self.order(Order::Stop);
    }

    /// Forgets the clusters that are not in `contexts`.
    pub fn keep(&self, contexts: Vec<String>) {
        self.order(Order::Keep(contexts));
    }

    /// Stops all, and waits until no plugin runs and no connection is open: the app quits.
    pub fn close(&self) {
        let running = self.lock().take();
        if let Some(Running { orders, thread }) = running {
            drop(orders);
            let _ = thread.join();
        }
    }

    fn lock(&self) -> MutexGuard<'_, Option<Running>> {
        self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Without a thread nothing is being read, and there is nothing to stop.
    fn order(&self, order: Order) {
        if let Some(running) = &*self.lock() {
            let _ = running.orders.send(order);
        }
    }
}
