//! The debug shells on the `kd-io` thread (T7 to T12): the read of their popup, then, once
//! confirmed, the one write, the wait, the lifeline and the shell itself.
//!
//! - **One write** (`kd_core::debug_container::add`), never sent again. Its tab is there
//!   before; closing it stops the wait.
//! - **A lifeline** (`kd_core::exec_stream::lifeline`) keeps the container alive. The shells of
//!   the app in one container share it: it goes with the last of them, and with the host. A
//!   container the app did not start has none: it is neither kept nor ended.
//! - **One log line** when the start ended: the context, the namespace, the Pod, the container
//!   and what happened. Never the image, which the user typed, nor a text of the cluster.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use kd_api::ObjectKey;
use kd_api::debug_shell::{DebugChoice, DebugEnd, DebugRead, DebugShell, DebugStep};
use kd_api::pod_shell::{ShellEnd, ShellId};
use kd_api::text::log_safe;
use kd_core::debug_container::{self, DebugOrder, PodPlace};
use kd_core::exec_stream::lifeline::Lifeline;
use kd_core::exec_stream::{ExecRequest, ExecStream};
use kd_core::identity::CanICheck;

use super::ClusterSession;
use super::shells_io::{ShellTasks, closed};
use crate::protected::DebugTask;
use crate::shell_sessions::Sessions;

/// The shell of a debug container. Its image has it: it runs the main program too.
const SHELL: &str = "sh";

/// A container: the uid of its Pod, and its name.
type Container = (String, String);

/// The lifelines held now, by container. The shells hold them; this only finds them.
#[derive(Clone, Default)]
pub(super) struct Lifelines(Arc<Mutex<BTreeMap<Container, Weak<Lifeline>>>>);

impl Lifelines {
    /// The lifeline of `container`, while a shell of the app holds it.
    fn of(&self, container: &Container) -> Option<Arc<Lifeline>> {
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        held.retain(|_, lifeline| lifeline.strong_count() > 0);
        held.get(container).and_then(Weak::upgrade)
    }

    fn share(&self, container: Container, lifeline: Lifeline) -> Arc<Lifeline> {
        let lifeline = Arc::new(lifeline);
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        held.insert(container, Arc::downgrade(&lifeline));
        lifeline
    }
}

/// What the popup of a debug container beside `target` says of `pod`.
pub(super) async fn read(session: &ClusterSession, pod: &ObjectKey, target: &str) -> DebugRead {
    let place = place_of(pod);
    match debug_container::read(&*session.transport, &place, target).await {
        Ok(pod) => DebugRead::Ready(pod),
        Err(end) => DebugRead::Refused(with_command(end, &place.namespace, session)),
    }
}

fn place_of(pod: &ObjectKey) -> PodPlace {
    PodPlace {
        namespace: pod.namespace.clone().unwrap_or_default(),
        pod: pod.name.clone(),
    }
}

/// `end`, with the command that checks the right it lacks.
fn with_command(end: DebugEnd, namespace: &str, session: &ClusterSession) -> DebugEnd {
    let DebugEnd::Forbidden {
        verb,
        resource,
        message,
        ..
    } = end
    else {
        return end;
    };
    let (plural, subresource) = match resource.split_once('/') {
        Some((plural, subresource)) => (plural, Some(subresource)),
        None => (resource.as_str(), None),
    };
    let check = CanICheck {
        verb: verb.clone(),
        resource: plural.to_string(),
        namespace: Some(namespace.to_string()),
    };
    let command = check.command_line(Some(&session.context));
    // `kubectl auth can-i` reads `pods/name` as the Pod `name`.
    let command = match subresource {
        Some(subresource) => command.map(|command| {
            let option = format!(" --subresource={subresource} --namespace=");
            command.replacen(" --namespace=", &option, 1)
        }),
        None => command,
    };
    DebugEnd::Forbidden {
        verb,
        resource,
        message,
        command,
    }
}

/// A debug shell to start: what its task needs.
struct Start {
    id: ShellId,
    sessions: Arc<Sessions>,
    session: ClusterSession,
    lifelines: Lifelines,
    /// The container to add; `None` to enter one that runs.
    order: Option<DebugOrder>,
    /// What keeps that one alive, when the app does.
    held: Option<Arc<Lifeline>>,
    container: Container,
    request: ExecRequest,
}

impl ShellTasks {
    /// Opens a confirmed debug shell. Its tab is there at once, whatever comes next.
    pub(super) fn open_debug(&mut self, session: &ClusterSession, task: DebugTask) {
        while self.tasks.try_join_next().is_some() {}
        let DebugTask {
            pod,
            target,
            facts,
            restricted,
            choice,
        } = task;
        let place = place_of(&pod);
        let (container, image, order) = match choice {
            DebugChoice::Enter { container } => {
                let image = facts.running.iter().find(|c| c.name == container);
                let image = image.map(|c| c.image.clone()).unwrap_or_default();
                (container, image, None)
            }
            DebugChoice::Add { image } => {
                // Without a random source: the API server refuses a name that is taken.
                let name = debug_container::container_name();
                let name = name.unwrap_or_else(|| String::from("debugger"));
                let order = DebugOrder {
                    place: place.clone(),
                    uid: facts.uid.clone(),
                    name: name.clone(),
                    image: image.clone(),
                    target: facts.joins.then(|| target.clone()),
                    restricted_user: restricted.then_some(facts.user),
                };
                (name, image, Some(order))
            }
        };
        let key = (facts.uid, container.clone());
        let held = self.lifelines.of(&key);
        let debug = DebugShell {
            target,
            image,
            restricted,
            ours: order.is_some() || held.is_some(),
        };
        let mut opened = self.sessions.add(
            &session.context,
            pod,
            container.clone(),
            SHELL.to_string(),
            Some(debug),
        );
        let start = Start {
            id: opened.id,
            sessions: Arc::clone(&self.sessions),
            session: session.clone(),
            lifelines: self.lifelines.clone(),
            order,
            held,
            container: key,
            request: ExecRequest {
                namespace: place.namespace,
                pod: place.pod,
                container,
                program: SHELL.to_string(),
            },
        };
        let sessions = Arc::clone(&self.sessions);
        self.tasks.spawn(async move {
            let id = opened.id;
            // Its tab closed meanwhile: a container that was added ends by itself.
            let started = tokio::select! {
                started = start.run() => started,
                () = closed(&mut opened.input) => return,
            };
            // Held until the shell ends, however it does.
            let (stream, _lifeline) = match started {
                Ok(started) => started,
                Err(end) => return sessions.ended(id, end),
            };
            sessions.opened(id);
            let output = |bytes: &[u8]| sessions.wrote(id, bytes);
            if let Some(end) = stream.run(opened.size, &mut opened.input, output).await {
                sessions.ended(id, end);
            }
        });
    }
}

impl Start {
    /// The shell, and what keeps its container alive.
    async fn run(self) -> Result<(ExecStream, Option<Arc<Lifeline>>), ShellEnd> {
        let transport = &*self.session.transport;
        let lifeline = match &self.order {
            None => self.held.clone(),
            Some(order) => {
                self.say(Some(DebugStep::Adding));
                let added = self.add(order).await;
                let code = added.as_ref().map_or_else(DebugEnd::name, |()| "ok");
                tracing::info!(
                    context = %log_safe(&self.session.context),
                    namespace = %log_safe(&order.place.namespace),
                    pod = %log_safe(&order.place.pod),
                    container = %log_safe(&order.name),
                    code,
                    "debug container answered"
                );
                added.map_err(ShellEnd::Debug)?;
                self.say(None);
                let place = &order.place;
                let lifeline = Lifeline::open(transport, &place.namespace, &place.pod, &order.name)
                    .await
                    .map_err(|end| self.not_attached(end))?;
                Some(self.lifelines.share(self.container.clone(), lifeline))
            }
        };
        let stream = ExecStream::open(transport, &self.request).await?;
        Ok((stream, lifeline))
    }

    /// What the tab says meanwhile.
    fn say(&self, step: Option<DebugStep>) {
        self.sessions.starting(self.id, step);
    }

    /// Adds the container and waits until it runs.
    async fn add(&self, order: &DebugOrder) -> Result<(), DebugEnd> {
        let transport = &*self.session.transport;
        let with_command = |end| with_command(end, &order.place.namespace, &self.session);
        debug_container::add(transport, order)
            .await
            .map_err(with_command)?;
        self.say(Some(DebugStep::Starting));
        debug_container::wait(transport, order)
            .await
            .map_err(with_command)
    }

    /// The account may add the container and not attach to it: the right it lacks is another one
    /// than for a shell.
    fn not_attached(&self, end: ShellEnd) -> ShellEnd {
        match end {
            ShellEnd::Forbidden { message } => {
                let end = debug_container::forbidden(message, "create", "pods/attach");
                let namespace = &self.request.namespace;
                ShellEnd::Debug(with_command(end, namespace, &self.session))
            }
            end => end,
        }
    }
}
