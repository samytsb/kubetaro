//! The readings of the page "All my clusters" ([`crate::clusters`]), on their own thread.
//!
//! - **A cluster gets a connection of its own** ([`second_cluster`](super::second_cluster)): the
//!   same as the one Compare makes, with the same approvals. It is dropped, and so closed, before
//!   anybody is told that the cluster was read.
//! - A context whose credentials come from a plugin waits for its turn to sign in: one at a time,
//!   from the request of its approval to the end of its login. Those that need no approval come
//!   first, so that a question nobody answers holds as little as possible.
//! - [`MAX_AT_ONCE`] clusters are read at a time. One that is signed in and waits for its turn
//!   keeps the next one from signing in: there is never a third.
//! - Whoever is skipped is dropped: its plugin is killed and its connection closes.
//! - The log has numbers only, never a name.

use std::collections::BTreeMap;
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use futures_util::FutureExt;
use kd_api::Code;
use kd_api::clusters::ClusterReading;
use kd_api::codes::param;
use kd_api::compare::OtherAccess;
use kd_api::connection::ConnectionFailure;
use kd_core::clusters::{Reach, read, version};
use tokio::sync::Semaphore;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::task::AbortHandle;

use super::Backend;
use super::approvals::FileApprovals;
use super::compare_io::{Tell, of, store_version};
use super::io::read_plugin_env;
use super::second_cluster::{SecondCluster, connect, look_up};
use super::setup::failure_code;
use crate::clock::system_now;
use crate::clusters::{ClusterStep, MAX_AT_ONCE, Order, Shared};
use crate::compare::ComparePart;
use crate::live::LiveConfig;

/// Follows the orders until nobody can give one.
pub(crate) fn run(orders: UnboundedReceiver<Order>, shared: Arc<Shared>) {
    run_on(orders, shared, Backend::Network);
}

/// The same, whose requests go to `backend`.
pub(super) fn run_on(mut orders: UnboundedReceiver<Order>, shared: Arc<Shared>, backend: Backend) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    let runtime = match runtime {
        Ok(runtime) => runtime,
        Err(error) => {
            tracing::warn!(error = %error.kind(), "the clusters cannot be read");
            return;
        }
    };
    let runner = Runner {
        shared,
        backend,
        tasks: Arc::default(),
        sign_in: Arc::new(Semaphore::new(1)),
        reading: Arc::new(Semaphore::new(MAX_AT_ONCE)),
    };
    runtime.block_on(async {
        let mut last = 0;
        while let Some(order) = orders.recv().await {
            last += 1;
            runner.follow(order, last);
        }
    });
    // The tasks end with the runtime: their plugins stop, and their connections close.
}

/// A cluster that is being read.
struct Task {
    /// The order it comes from: a later one replaces it.
    order: u64,
    /// `None` until its turn is known.
    run: Option<Run>,
}

struct Run {
    abort: AbortHandle,
    /// Takes the fingerprints the user approved.
    approved: UnboundedSender<String>,
}

type Tasks = BTreeMap<String, Task>;

#[derive(Clone)]
struct Runner {
    shared: Arc<Shared>,
    backend: Backend,
    tasks: Arc<Mutex<Tasks>>,
    /// Held from the approval of a plugin to the end of its login.
    sign_in: Arc<Semaphore>,
    /// Held while a cluster is read.
    reading: Arc<Semaphore>,
}

impl Runner {
    fn tasks(&self) -> MutexGuard<'_, Tasks> {
        self.tasks.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn follow(&self, order: Order, number: u64) {
        match order {
            Order::Read { config, contexts } => self.begin(*config, contexts, number),
            Order::Approve(fingerprint) => {
                let tasks = self.tasks();
                for run in tasks.values().filter_map(|task| task.run.as_ref()) {
                    let _ = run.approved.send(fingerprint.clone());
                }
            }
            Order::Skip(context) => self.end_all(|name| *name == context),
            Order::Stop => self.end_all(|_| true),
            Order::Keep(contexts) => {
                self.end_all(|name| !contexts.contains(name));
                self.shared
                    .change(|states| states.retain(|name, _| contexts.contains(name)));
            }
        }
    }

    /// Ends what is being done for the contexts of `which`. What was read before stays.
    fn end_all(&self, which: impl Fn(&String) -> bool) {
        let mut ended = Vec::new();
        self.tasks().retain(|name, task| {
            if !which(name) {
                return true;
            }
            if let Some(run) = &task.run {
                run.abort.abort();
            }
            ended.push(name.clone());
            false
        });
        if ended.is_empty() {
            return;
        }
        self.shared.change(|states| {
            for name in ended {
                states.entry(name).or_default().step = ClusterStep::Rest;
            }
        });
    }

    fn begin(&self, config: LiveConfig, contexts: Vec<String>, number: u64) {
        let mut names = Vec::new();
        {
            let mut tasks = self.tasks();
            for name in contexts {
                if tasks.contains_key(&name) {
                    continue;
                }
                let task = Task {
                    order: number,
                    run: None,
                };
                tasks.insert(name.clone(), task);
                names.push(name);
            }
        }
        if names.is_empty() {
            return;
        }
        self.shared.change(|states| {
            for name in &names {
                states.entry(name.clone()).or_default().step =
                    ClusterStep::Waiting { sign_in: false };
            }
        });
        let runner = self.clone();
        tokio::spawn(async move { runner.plan(config, names, number).await });
    }

    /// Reads the environment of the plugins and the kubeconfig, then starts each context. It
    /// contacts nothing.
    async fn plan(self, config: LiveConfig, names: Vec<String>, number: u64) {
        let env = read_plugin_env(&config.env).await;
        let approvals = Arc::new(FileApprovals::new(config.dirs.approvals_file()));
        let second = Arc::new(SecondCluster {
            config,
            env,
            approvals,
            backend: self.backend.clone(),
        });
        let mut turns = Vec::new();
        for name in names {
            match look_up(&second, &name) {
                Ok(access) => turns.push((name, access)),
                Err(failure) => self.end(&name, number, Err(failure)),
            }
        }
        turns.sort_by_key(|(_, access)| (access.plugin.is_some(), !access.approved));
        for (name, access) in turns {
            self.start(&second, name, access, number);
        }
    }

    fn start(&self, second: &Arc<SecondCluster>, name: String, access: OtherAccess, number: u64) {
        let mut tasks = self.tasks();
        // Skipped meanwhile.
        let Some(task) = tasks.get_mut(&name).filter(|task| task.order == number) else {
            return;
        };
        let (approved, answers) = unbounded_channel();
        let (runner, second) = (self.clone(), Arc::clone(second));
        let running = tokio::spawn(async move {
            let read = runner.read_one(&second, &name, access, answers);
            // A row never stays on "reading".
            let read = AssertUnwindSafe(read).catch_unwind().await;
            let read = read.unwrap_or_else(|_| Err(failure_code(Code::WatchError)));
            runner.end(&name, number, read);
        });
        task.run = Some(Run {
            abort: running.abort_handle(),
            approved,
        });
    }

    fn say(&self, name: &str, step: ClusterStep) {
        self.shared
            .change(|states| states.entry(name.to_string()).or_default().step = step);
    }

    /// Keeps what came of the order `number`, unless it was skipped.
    fn end(&self, name: &str, number: u64, read: Result<Read, ConnectionFailure>) {
        {
            let mut tasks = self.tasks();
            if tasks.get(name).is_none_or(|task| task.order != number) {
                return;
            }
            tasks.remove(name);
        }
        self.shared.change(|states| {
            let state = states.entry(name.to_string()).or_default();
            match read {
                Ok(read) => {
                    state.step = ClusterStep::Rest;
                    state.reading = Some(read.reading);
                    state.user = read.user;
                }
                Err(failure) => {
                    let at = system_now();
                    state.step = ClusterStep::Failed { at, failure };
                }
            }
        });
    }

    /// Connects to `name`, reads it once, and closes the connection.
    async fn read_one(
        &self,
        second: &SecondCluster,
        name: &str,
        access: OtherAccess,
        answers: UnboundedReceiver<String>,
    ) -> Result<Read, ConnectionFailure> {
        let waits = |sign_in| self.say(name, ClusterStep::Waiting { sign_in });
        let closed = |_| failure_code(Code::WatchError);
        let (mut sign_in, mut slot) = (None, None);
        if access.plugin.is_some() {
            waits(true);
            sign_in = Some(self.sign_in.acquire().await.map_err(closed)?);
        } else {
            slot = Some(self.reading.acquire().await.map_err(closed)?);
        }
        let tell: Tell = {
            let (runner, name) = (self.clone(), name.to_string());
            Arc::new(move |part| match part {
                ComparePart::Approval(request) => runner.say(&name, ClusterStep::Approval(request)),
                ComparePart::Connecting(state) => runner.say(&name, ClusterStep::Connecting(state)),
                _ => {}
            })
        };
        let session = connect(second, name, answers, &tell).await?;
        if slot.is_none() {
            waits(false);
            slot = Some(self.reading.acquire().await.map_err(closed)?);
        }
        drop(sign_in);
        self.say(name, ClusterStep::Reading);
        let transport = &*session.transport;
        let version = version(transport).await.map_err(|code| {
            let mut failure = failure_code(code);
            let server = (param::SERVER.to_string(), access.server);
            let context = (param::CONTEXT.to_string(), name.to_string());
            failure.params.extend([server, context]);
            failure
        })?;
        let stores = store_version(transport).await;
        let settings = &second.config.settings;
        let reach = Reach {
            namespace: second.target(name)?.spec.namespace,
            others: second.config.fallback_namespaces.clone(),
            cap: usize::try_from(settings.namespace_cap).unwrap_or(usize::MAX),
        };
        let facts = read(transport, version, of(&stores), &reach).await;
        let user = session.user.clone();
        // Closed before anybody is told that it was read.
        drop(session);
        drop(slot);
        let reading = facts.reading(system_now());
        tracing::debug!(
            critical = reading.critical,
            attention = reading.attention,
            gaps = reading.gaps.len(),
            "a cluster was read once"
        );
        Ok(Read { reading, user })
    }
}

/// What came of a cluster.
struct Read {
    reading: ClusterReading,
    user: Option<String>,
}
