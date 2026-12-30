//! What the incident report reads ([`kd_api::incident`], rules Y of `docs/behaviour.md`).
//!
//! - [`held`] looks in the state only: the Warning Events about the objects of the problem,
//!   and the container that fails. No request.
//! - [`read_log`] reads its last lines: one `GET` of `pods/log`, and a second one of the
//!   current run when the kubelet does not have the run before any more. The lines go
//!   through [`crate::assistant::redact`] before they leave this module, as one text: a key
//!   on several lines is hidden whole.
//!
//! Which container fails: among the Pods the problem names and those of the workloads it
//! names, one that is not ready before one that failed and came back, one that wrote a log
//! before one that never started, then the last that failed. A resolved problem has only
//! the ones that failed while it lasted.
//!
//! No value of a Secret is read here: the state has none, and a log line is what a
//! container wrote.

use std::collections::{HashMap, HashSet, VecDeque};

use kd_api::codes::param;
use kd_api::detail::{ContainerRole, ContainerStateView, ContainerView};
use kd_api::incident::{
    INCIDENT_LOG_LINE_CHARS, INCIDENT_LOG_LINES, INCIDENT_MAX_EVENTS, INCIDENT_MAX_OBJECTS,
    IncidentContainer, IncidentEvent, IncidentLine, IncidentLog, IncidentObject,
};
use kd_api::resources::ResourceId;
use kd_api::time::DurationMillis;
use kd_api::{Code, Kind, ObjectKey, Params, UnixMillis};

use crate::assistant::redact::redact_numbered;
use crate::detail::container_views;
use crate::live::{ApiTransport, HasCode};
use crate::model::event::EventType;
use crate::model::pod::PodPhase;
use crate::model::{Pod, State};
use crate::pod_logs::{LogOpen, LogRequest, LogStart, RawLogLine, open_logs};
use crate::workload_pods::pods_of;

/// How long before a problem starts a warning still says something about it.
const EVENTS_BEFORE: DurationMillis = 60 * 60_000;

/// How long after a problem ended what failed is still of it: the app sees an end a little
/// after it.
const AFTER_END: DurationMillis = 60_000;

/// What the state says of a problem.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    /// The warnings about its objects, the newest first.
    pub events: Vec<IncidentEvent>,
    /// How many are left out.
    pub more_events: u32,
    /// The Events of one of its namespaces cannot be read (403).
    pub events_refused: bool,
    /// The container that fails.
    pub container: Option<IncidentContainer>,
    /// Its log, as far as the state tells: [`IncidentLog::Reading`] when it must be read
    /// with [`Held::request`].
    pub log: IncidentLog,
    /// What to read of it.
    pub request: Option<LogRequest>,
}

/// When a problem was there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Span {
    /// Its start, if known.
    pub since: Option<UnixMillis>,
    /// Its end, when it is resolved.
    pub until: Option<UnixMillis>,
}

impl Span {
    /// Whether something that happened at `at` can be of the problem.
    fn holds(&self, at: UnixMillis) -> bool {
        self.since.is_none_or(|since| at >= since) && !self.is_after(at)
    }

    /// Whether `at` comes after the end.
    fn is_after(&self, at: UnixMillis) -> bool {
        self.until
            .is_some_and(|until| at > until.saturating_add(AFTER_END))
    }
}

/// What `state` holds about `objects`, the objects of a problem that was there over `span`.
pub fn held(state: &State, objects: &[IncidentObject], span: Span) -> Held {
    let objects = &objects[..objects.len().min(INCIDENT_MAX_OBJECTS)];
    let pods = pods(state, objects);
    let (events, more_events) = events(state, objects, &pods, span);
    let found = failing(&pods, span);
    let (log, request) = match &found {
        None => (IncidentLog::NoContainer, None),
        Some((container, run)) => match run {
            Run::None { reason } => (
                IncidentLog::NotStarted {
                    reason: reason.clone(),
                },
                None,
            ),
            Run::Current | Run::Previous => (
                IncidentLog::Reading,
                Some(LogRequest {
                    namespace: container.pod.namespace.clone().unwrap_or_default(),
                    pod: container.pod.name.clone(),
                    container: container.view.name.clone(),
                    previous: *run == Run::Previous,
                    follow: false,
                    // One more than what is kept says whether it wrote more before.
                    start: LogStart::Tail(INCIDENT_LOG_LINES + 1),
                }),
            ),
        },
    };
    Held {
        events,
        more_events,
        events_refused: objects
            .iter()
            .any(|object| state.events_refused(object.key.namespace.as_deref())),
        container: found.map(|(container, _)| container),
        log,
        request,
    }
}

/// The Pods of the problem: those it names, then those of the workloads it names.
fn pods<'s>(state: &'s State, objects: &[IncidentObject]) -> Vec<(ObjectKey, &'s Pod)> {
    let named = objects
        .iter()
        .filter(|object| object.key.kind == Kind::Pod)
        .filter_map(|object| Some((object.key.clone(), state.pods.get(&object.key)?)));
    let owned = objects
        .iter()
        .filter_map(workload)
        .flat_map(|workload| pods_of(state, &workload))
        .map(|pod| (pod.meta.key(Kind::Pod), pod));
    let mut seen = HashSet::new();
    named
        .chain(owned)
        .filter(|(key, _)| seen.insert(key.clone()))
        .collect()
}

/// The key of a workload as [`pods_of`] takes it: the owner of a Pod has its kind beside its
/// key only.
fn workload(object: &IncidentObject) -> Option<ObjectKey> {
    let kind = match object.key.kind {
        Kind::Resource(_) => object.key.kind,
        Kind::Owner => {
            let (group, plural) = match object.kind.as_str() {
                "Deployment" => ("apps", "deployments"),
                "StatefulSet" => ("apps", "statefulsets"),
                "DaemonSet" => ("apps", "daemonsets"),
                "ReplicaSet" => ("apps", "replicasets"),
                "Job" => ("batch", "jobs"),
                _ => return None,
            };
            Kind::Resource(ResourceId::of(group, plural))
        }
        _ => return None,
    };
    Some(ObjectKey {
        kind,
        ..object.key.clone()
    })
}

/// The object an Event names: its kind, its namespace and its name.
type Named = (String, Option<String>, String);

/// The Warning Events about the objects, the newest first, and how many are left out. The
/// same one on several objects is counted once: a message names its own Pod, which does not
/// make it another one.
fn events(
    state: &State,
    objects: &[IncidentObject],
    pods: &[(ObjectKey, &Pod)],
    span: Span,
) -> (Vec<IncidentEvent>, u32) {
    let named: HashSet<Named> = objects
        .iter()
        .map(|object| (&object.key, object.kind.clone()))
        .chain(pods.iter().map(|(key, _)| (key, "Pod".to_string())))
        .map(|(key, kind)| (kind, key.namespace.clone(), key.name.clone()))
        .collect();
    let mut same: HashMap<(Named, String), (IncidentEvent, HashSet<String>)> = HashMap::new();
    for event in state.events.values() {
        if event.event_type != EventType::Warning {
            continue;
        }
        let kind = event.involved.kind.to_string();
        let namespace = event
            .involved
            .namespace
            .as_ref()
            .map(|name| name.to_string());
        let name = event.involved.name.to_string();
        if !named.contains(&(kind.clone(), namespace.clone(), name.clone())) {
            continue;
        }
        let last_at = event.sort_time();
        let first_at = event.first_at.unwrap_or(last_at).min(last_at);
        let too_old = span
            .since
            .is_some_and(|since| last_at < since.saturating_sub(EVENTS_BEFORE));
        if too_old || span.is_after(first_at) {
            continue;
        }
        let reason = event.reason.as_ref().map(|reason| reason.to_string());
        let message = event
            .message
            .as_ref()
            .map(|message| message.as_str().trim().to_string())
            .filter(|message| !message.is_empty());
        let mut said = message.clone().unwrap_or_default().replace(&name, "");
        if let Some(uid) = &event.involved.uid {
            said = said.replace(&uid.to_string(), "");
        }
        let count = event.count.max(1);
        let key = (
            (
                kind.clone(),
                namespace.clone(),
                reason.clone().unwrap_or_default(),
            ),
            said,
        );
        let (known, names) = same.entry(key).or_insert_with(|| {
            let new = IncidentEvent {
                kind,
                namespace,
                name: name.clone(),
                objects: 0,
                reason,
                message: message.clone(),
                count: 0,
                first_at,
                last_at,
            };
            (new, HashSet::new())
        });
        known.count = known.count.saturating_add(count);
        known.first_at = known.first_at.min(first_at);
        // The names decide between two of the same time, whatever the order of the state.
        if (last_at, &known.name) > (known.last_at, &name) {
            known.last_at = last_at;
            known.name.clone_from(&name);
            known.message = message;
        }
        names.insert(name);
        known.objects = u32::try_from(names.len()).unwrap_or(u32::MAX);
    }
    let mut events: Vec<IncidentEvent> = same.into_values().map(|(event, _)| event).collect();
    events.sort_by(|a, b| {
        let rest = |event: &IncidentEvent| {
            (
                event.kind.clone(),
                event.name.clone(),
                event.reason.clone(),
                event.message.clone(),
            )
        };
        b.last_at
            .cmp(&a.last_at)
            .then_with(|| rest(a).cmp(&rest(b)))
    });
    let more = events.len().saturating_sub(INCIDENT_MAX_EVENTS);
    events.truncate(INCIDENT_MAX_EVENTS);
    (events, u32::try_from(more).unwrap_or(u32::MAX))
}

/// Which run of a container has the lines to read.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Run {
    /// It never started.
    None {
        /// Why.
        reason: Option<String>,
    },
    /// The current one, or the last one of a container that ended.
    Current,
    /// The one before.
    Previous,
}

/// The container that fails, and which of its runs to read.
fn failing(pods: &[(ObjectKey, &Pod)], span: Span) -> Option<(IncidentContainer, Run)> {
    let mut best: Option<(Rank, IncidentContainer, Run)> = None;
    for (key, pod) in pods {
        if pod.phase == Some(PodPhase::Succeeded) {
            continue;
        }
        for view in container_views(pod) {
            let Some((rank, run)) = rank(&view, span) else {
                continue;
            };
            // The first one named wins between two that are the same.
            if best.as_ref().is_none_or(|(known, ..)| rank > *known) {
                let container = IncidentContainer {
                    pod: key.clone(),
                    view,
                };
                best = Some((rank, container, run));
            }
        }
    }
    best.map(|(_, container, run)| (container, run))
}

/// What chooses between two containers that fail, the most important first.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Rank {
    /// It is not ready now.
    fails_now: bool,
    /// It wrote a log, or could have.
    ran: bool,
    /// The kubelet says why it waits, and it is not for another container.
    told: bool,
    /// When it failed last.
    failed_at: Option<UnixMillis>,
    restarts: u32,
}

/// The rank of a container that fails or failed over `span`; `None` for one that does not.
fn rank(view: &ContainerView, span: Span) -> Option<(Rank, Run)> {
    let (done, waiting) = match &view.state {
        ContainerStateView::Terminated { exit_code: 0, .. } => (true, None),
        ContainerStateView::Waiting { reason, .. } => (false, Some(reason.clone())),
        _ => (false, None),
    };
    // What fails now is not of a problem that is over.
    let fails_now =
        span.until.is_none() && !view.ready && !done && view.role != ContainerRole::Ephemeral;
    let failed_at = view
        .last_terminated
        .as_ref()
        .filter(|last| last.exit_code != 0)
        .and_then(|last| last.finished_at)
        .filter(|at| span.holds(*at));
    if !fails_now && failed_at.is_none() {
        return None;
    }
    let run = match (&view.state, &view.last_terminated) {
        (ContainerStateView::Waiting { .. } | ContainerStateView::Unknown, Some(_)) => {
            Run::Previous
        }
        (ContainerStateView::Waiting { reason, .. }, None) => Run::None {
            reason: reason.clone(),
        },
        (ContainerStateView::Unknown, None) => Run::None { reason: None },
        (ContainerStateView::Running, _) if failed_at.is_some() => Run::Previous,
        (ContainerStateView::Running | ContainerStateView::Terminated { .. }, _) => Run::Current,
    };
    let told = waiting
        .flatten()
        .is_some_and(|reason| !matches!(&*reason, "PodInitializing" | "ContainerCreating"));
    let rank = Rank {
        fails_now,
        ran: !matches!(run, Run::None { .. }),
        told,
        failed_at,
        restarts: view.restart_count,
    };
    Some((rank, run))
}

/// Reads the last lines `request` asks for, without what looks like a secret in them. When
/// the run before is gone, those of the current one.
pub async fn read_log(transport: &dyn ApiTransport, request: &LogRequest) -> IncidentLog {
    let opened = match open_logs(transport, request).await {
        LogOpen::Failed {
            code: Code::LogsNoPreviousContainer,
            ..
        } if request.previous => {
            let current = LogRequest {
                previous: false,
                ..request.clone()
            };
            return read(open_logs(transport, &current).await, false).await;
        }
        opened => opened,
    };
    read(opened, request.previous).await
}

/// The lines of an open stream.
async fn read(opened: LogOpen, previous: bool) -> IncidentLog {
    let mut reader = match opened {
        LogOpen::Streaming(reader) => reader,
        LogOpen::WaitingToStart { reason } => return IncidentLog::NotStarted { reason },
        // Without the sentence of the cluster: it may name the Node or the server, which never
        // go into a report.
        LogOpen::Failed { code, mut params } | LogOpen::Interrupted { code, mut params } => {
            params.remove(param::MESSAGE);
            return IncidentLog::Failed { code, params };
        }
    };
    let keep = INCIDENT_LOG_LINES as usize;
    let mut last: VecDeque<RawLogLine> = VecDeque::new();
    let mut more = false;
    while let Some(batch) = reader.next_batch().await {
        match batch {
            Ok(batch) => {
                last.extend(batch);
                while last.len() > keep {
                    last.pop_front();
                    more = true;
                }
            }
            // The oldest lines come first: what was read ends before the failure, and would
            // be taken for it.
            // Without the parameters of the error: they name the server.
            Err(error) => {
                return IncidentLog::Failed {
                    code: error.code(),
                    params: Params::new(),
                };
            }
        }
    }
    IncidentLog::Read {
        previous,
        lines: hidden_lines(&last),
        more,
    }
}

/// The lines without what looks like a secret, then cut to their longest: a cut first could
/// leave half of a token.
fn hidden_lines(lines: &VecDeque<RawLogLine>) -> Vec<IncidentLine> {
    let text = lines
        .iter()
        // A carriage return would make two lines of one.
        .map(|line| line.text.replace(['\n', '\r'], " "))
        .collect::<Vec<_>>()
        .join("\n");
    if lines.is_empty() {
        return Vec::new();
    }
    redact_numbered(&text)
        .into_iter()
        .map(|(number, line)| IncidentLine {
            at: lines.get(number).and_then(RawLogLine::at_millis),
            text: cut(line.text),
            hidden: line.hidden,
        })
        .collect()
}

/// `text`, at most [`INCIDENT_LOG_LINE_CHARS`] characters.
fn cut(text: String) -> String {
    match text.char_indices().nth(INCIDENT_LOG_LINE_CHARS) {
        None => text,
        Some((end, _)) => format!("{}…", text[..end].trim_end()),
    }
}

#[cfg(test)]
mod tests;
