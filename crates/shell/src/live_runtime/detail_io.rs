//! The detail requests of the live host on the `kd-io` thread: the YAML GET and the log
//! streams.
//!
//! [`DetailTasks`] lives as long as one connected session: it runs at most one YAML
//! request and the log streams of one session (one for a Pod, one per Pod for a
//! workload), each as a tokio task over the session transport. The
//! YAML answer goes to the engine thread as [`EngineInput::Detail`]; the news of the
//! log streams goes through a bounded channel ([`super::STREAM_NEWS_IN_FLIGHT`]): while
//! it is full the log tasks wait instead of reading more lines. A cancel
//! aborts the task (its connection closes); the end of the session aborts them all and
//! tells the engine thread (the streams are cut, the YAML request fails offline). Outside
//! a session, [`refuse`] answers at once with `detail.offline`.
//!
//! - YAML: a Secret is read in full ([`secret_yaml`]: one GET of the object, the user's
//!   own RBAC decides; `data` stays base64 like `kubectl get -o yaml`); on a 403 no
//!   other GET is sent, and the engine thread shows the metadata the host already
//!   holds. Any other kind is read with one plain GET (`watch::get_object`).
//!   The text is built by `kd_core::yaml`, which skips while reading what the tab never
//!   shows (annotation values outside the allowlist, `managedFields`); the raw body is
//!   dropped right after, and the text is never stored nor logged. It goes to the
//!   detail of the UI only: nothing the assistant reads holds it. The object it shows
//!   (`kd_core::edit::EditBase`) goes to the engine thread's detail host, for an edit
//!   of the tab; it never leaves the host.
//! - Logs: `kd_core::pod_logs`; a container not started yet is asked again every
//!   [`WAIT_RETRY`]; a resumed stream drops the lines already received.

use std::collections::BTreeMap;
use std::time::Duration;

use crossbeam_channel::Sender;
use kd_api::codes::param;
use kd_api::{Code, Kind, ObjectKey, Params};
use kd_core::live::{ApiTransport, HasCode, ResourceSpec, params_of};
use kd_core::pod_logs::{LogOpen, LogRequest, ResumeFilter, open_logs};
use kd_core::secret_values::{SecretRead, SecretYamlOutcome, read_secret_yaml};
use kd_core::watch::{GetOutcome, get_object};
use kd_core::yaml::{MAX_YAML_SOURCE_BYTES, yaml_tab_with_base};
use tokio::task::AbortHandle;

use super::protected_io::add_can_i;
use super::{ClusterSession, EngineInput, StreamNews};
use crate::detail::{DetailAction, DetailInput, StreamRequest, StreamUpdate, YamlOutcome};

/// How often a container that has not started is asked again.
const WAIT_RETRY: Duration = Duration::from_secs(2);

/// The detail requests of one connected session.
pub(super) struct DetailTasks {
    session: ClusterSession,
    inputs: Sender<EngineInput>,
    /// The bounded channel of the log stream news.
    stream_news: tokio::sync::mpsc::Sender<StreamNews>,
    /// The ESO version served, for the YAML of ESO objects.
    eso_version: Option<String>,
    yaml: Option<(u64, ObjectKey, AbortHandle)>,
    /// The log streams, by number.
    streams: BTreeMap<u64, AbortHandle>,
}

impl DetailTasks {
    /// No request yet.
    pub(super) fn new(
        session: ClusterSession,
        inputs: Sender<EngineInput>,
        stream_news: tokio::sync::mpsc::Sender<StreamNews>,
        eso_version: Option<String>,
    ) -> Self {
        DetailTasks {
            session,
            inputs,
            stream_news,
            eso_version,
            yaml: None,
            streams: BTreeMap::new(),
        }
    }

    /// Takes the ESO version served, found after the session started.
    pub(super) fn set_eso_version(&mut self, version: Option<String>) {
        self.eso_version = version;
    }

    /// Does one action of the engine thread.
    pub(super) fn execute(&mut self, action: DetailAction) {
        match action {
            DetailAction::FetchYaml { request, key } => {
                self.abort_yaml();
                let session = self.session.clone();
                let inputs = self.inputs.clone();
                let eso_version = self.eso_version.clone();
                let task_key = key.clone();
                let task = tokio::spawn(async move {
                    let version = eso_version.as_deref();
                    let mut outcome = fetch_yaml(&*session.transport, &task_key, version).await;
                    if let Some(resource) = resource_of(task_key.kind, version) {
                        let (group, plural) = (&resource.group, &resource.plural);
                        add_yaml_check(&mut outcome, group, plural, &task_key, &session);
                    }
                    let _ = inputs.send(EngineInput::Detail(DetailInput::Yaml {
                        request,
                        key: task_key,
                        outcome,
                    }));
                });
                self.yaml = Some((request, key, task.abort_handle()));
            }
            DetailAction::CancelYaml => self.abort_yaml(),
            DetailAction::OpenStream(request) => {
                self.streams.retain(|_, task| !task.is_finished());
                let stream = request.stream;
                let news = self.stream_news.clone();
                let task = tokio::spawn(run_stream(self.session.clone(), request, news));
                self.streams.insert(stream, task.abort_handle());
            }
            DetailAction::CancelStream { stream } => {
                if let Some(task) = self.streams.remove(&stream) {
                    task.abort();
                }
            }
        }
    }

    fn abort_yaml(&mut self) {
        if let Some((_, _, task)) = self.yaml.take() {
            task.abort();
        }
    }

    fn abort_streams(&mut self) {
        for task in std::mem::take(&mut self.streams).into_values() {
            task.abort();
        }
    }

    /// The session ended (connection lost, watches restarted on a new transport): the
    /// requests still running are stopped and the engine thread is told (it reads the
    /// stream news still queued before this cut).
    pub(super) fn end(&mut self, code: Code) {
        if let Some((request, key, task)) = self.yaml.take()
            && !task.is_finished()
        {
            task.abort();
            let outcome = YamlOutcome::Failed {
                code: Code::DetailOffline,
                params: Params::new(),
            };
            let _ = self.inputs.send(EngineInput::Detail(DetailInput::Yaml {
                request,
                key,
                outcome,
            }));
        }
        for (stream, task) in std::mem::take(&mut self.streams) {
            if task.is_finished() {
                continue;
            }
            task.abort();
            let update = StreamUpdate::Cut {
                code,
                params: Params::new(),
            };
            let _ = self
                .inputs
                .send(EngineInput::Detail(DetailInput::Stream { stream, update }));
        }
    }
}

impl Drop for DetailTasks {
    fn drop(&mut self) {
        self.abort_yaml();
        self.abort_streams();
    }
}

/// Answers an action that arrived outside a connected session: `detail.offline`.
pub(super) fn refuse(inputs: &Sender<EngineInput>, action: DetailAction) {
    let offline = || (Code::DetailOffline, Params::new());
    let input = match action {
        DetailAction::FetchYaml { request, key } => {
            let (code, params) = offline();
            DetailInput::Yaml {
                request,
                key,
                outcome: YamlOutcome::Failed { code, params },
            }
        }
        DetailAction::OpenStream(request) => {
            let (code, params) = offline();
            DetailInput::Stream {
                stream: request.stream,
                update: StreamUpdate::Failed { code, params },
            }
        }
        DetailAction::CancelYaml | DetailAction::CancelStream { .. } => return,
    };
    let _ = inputs.send(EngineInput::Detail(input));
}

/// The resource of a kind for the YAML tab; `None` for an owner (its real kind is not
/// known) and for ESO kinds when ESO is not served.
fn resource_of(kind: Kind, eso_version: Option<&str>) -> Option<ResourceSpec> {
    let full = |plural: &str| ResourceSpec {
        kind,
        group: String::new(),
        version: "v1".to_string(),
        plural: plural.to_string(),
        namespaced: true,
        metadata_only: false,
    };
    match kind {
        Kind::Pod => Some(ResourceSpec::pods()),
        // Read by `secret_yaml` (its own full GET; the held metadata on a 403).
        Kind::Secret => Some(ResourceSpec::secrets_metadata()),
        Kind::ConfigMap => Some(full("configmaps")),
        Kind::Event => Some(ResourceSpec::events()),
        Kind::ExternalSecret => eso_version.map(ResourceSpec::external_secrets),
        Kind::SecretStore => eso_version.map(ResourceSpec::secret_stores),
        Kind::ClusterSecretStore => eso_version.map(ResourceSpec::cluster_secret_stores),
        // The kinds of the generic browser are read by `kinds_io` (their resource is
        // in the discovered kinds).
        Kind::Owner | Kind::Resource(_) => None,
    }
}

/// Reads the YAML of `key`.
async fn fetch_yaml(
    transport: &dyn ApiTransport,
    key: &ObjectKey,
    eso_version: Option<&str>,
) -> YamlOutcome {
    let Some(resource) = resource_of(key.kind, eso_version) else {
        return YamlOutcome::Failed {
            code: Code::ReadFailed,
            params: object_params(key),
        };
    };
    if key.kind == Kind::Secret {
        return secret_yaml(transport, key).await;
    }
    let outcome = get_object(
        transport,
        &resource,
        key.namespace.as_deref(),
        &key.name,
        MAX_YAML_SOURCE_BYTES,
    )
    .await;
    match outcome {
        GetOutcome::Found(raw) => {
            let read = yaml_tab_with_base(key.kind, raw.json());
            // The raw body is not kept once read.
            drop(raw);
            match read {
                Some((text, base)) => YamlOutcome::Ready {
                    text,
                    metadata_only: false,
                    base: Some(base),
                },
                None => YamlOutcome::Failed {
                    code: Code::ReadFailed,
                    params: object_params(key),
                },
            }
        }
        outcome => yaml_failure(key, &resource, outcome),
    }
}

/// The YAML of a Secret (also one of the generic browser): one full GET of the object
/// (`kd_core::secret_values::read_secret_yaml`), `data` in base64. On a 403 nothing
/// more is sent: [`YamlOutcome::SecretForbidden`] lets the engine thread show the
/// metadata the host already holds (`crate::detail::held_secret`). A second GET would
/// be refused too: RBAC checks `get secrets`, not the `Accept` header. A key that is
/// not a readable Secret fails at once (`protected.invalid_target`): it is never
/// handed to a plain GET.
pub(super) async fn secret_yaml(transport: &dyn ApiTransport, key: &ObjectKey) -> YamlOutcome {
    let Some(read) = SecretRead::of(key) else {
        return YamlOutcome::Failed {
            code: Code::ProtectedInvalidTarget,
            params: object_params(key),
        };
    };
    match read_secret_yaml(transport, &read).await {
        SecretYamlOutcome::Ready(text, base) => YamlOutcome::Ready {
            text,
            metadata_only: false,
            base: Some(base),
        },
        SecretYamlOutcome::Forbidden => YamlOutcome::SecretForbidden,
        SecretYamlOutcome::Absent => {
            yaml_failure(key, &ResourceSpec::secrets_metadata(), GetOutcome::Absent)
        }
        SecretYamlOutcome::Failed { code, params } => YamlOutcome::Failed { code, params },
    }
}

/// Adds to a refused YAML GET of `key` the command that checks the right.
pub(super) fn add_yaml_check(
    outcome: &mut YamlOutcome,
    group: &str,
    plural: &str,
    key: &ObjectKey,
    session: &ClusterSession,
) {
    if let YamlOutcome::Failed {
        code: Code::RbacForbidden,
        params,
    } = outcome
    {
        let namespace = key.namespace.as_deref();
        add_can_i(params, "get", group, plural, namespace, session);
    }
}

/// The object `key` in the parameters of a code: its kind, its namespace and its name.
fn object_params(key: &ObjectKey) -> Params {
    params_of([
        (param::KIND, Some(key.kind.as_str().to_string())),
        (param::NAMESPACE, key.namespace.clone()),
        (param::NAME, Some(key.name.clone())),
    ])
}

/// The failure of a YAML GET of `key` on `resource` (`outcome` is not `Found`).
fn yaml_failure(key: &ObjectKey, resource: &ResourceSpec, outcome: GetOutcome) -> YamlOutcome {
    match outcome {
        GetOutcome::Absent => YamlOutcome::Failed {
            code: Code::DetailNotFound,
            params: object_params(key),
        },
        GetOutcome::Forbidden => YamlOutcome::Failed {
            code: Code::RbacForbidden,
            params: params_of([
                (param::KIND, Some(key.kind.as_str().to_string())),
                (param::NAMESPACE, key.namespace.clone()),
                (param::VERB, Some("get".to_string())),
                (param::RESOURCE, Some(resource.plural.clone())),
            ]),
        },
        GetOutcome::Failed(failure) => {
            let mut params = object_params(key);
            if let Some(status) = failure.http_status {
                params.insert(param::STATUS.to_string(), status.to_string());
            }
            YamlOutcome::Failed {
                code: failure.code,
                params,
            }
        }
        GetOutcome::Found(_) => YamlOutcome::Failed {
            code: Code::ReadFailed,
            params: object_params(key),
        },
    }
}

/// Runs one log stream until it ends, fails or is aborted. Each piece of news waits for
/// room in the bounded `news` channel.
async fn run_stream(
    session: ClusterSession,
    request: StreamRequest,
    news: tokio::sync::mpsc::Sender<StreamNews>,
) {
    let stream = request.stream;
    let send = |update: StreamUpdate| {
        let news = news.clone();
        async move {
            // The engine thread is gone only when the host stops.
            let _ = news.send((stream, update)).await;
        }
    };
    let log_request = LogRequest {
        namespace: request.target.object.namespace.clone().unwrap_or_default(),
        pod: request.target.object.name.clone(),
        container: request.target.container.clone(),
        previous: request.target.previous,
        follow: request.follow,
        start: request.start,
    };
    let mut filter = request.resume.map(ResumeFilter::new);
    loop {
        match open_logs(&*session.transport, &log_request).await {
            LogOpen::Streaming(mut reader) => {
                send(StreamUpdate::Streaming).await;
                loop {
                    match reader.next_batch().await {
                        Some(Ok(lines)) => {
                            let lines: Vec<_> = match filter.as_mut() {
                                Some(filter) => {
                                    lines.into_iter().filter(|line| filter.keep(line)).collect()
                                }
                                None => lines,
                            };
                            if !lines.is_empty() {
                                send(StreamUpdate::Lines(lines)).await;
                            }
                        }
                        Some(Err(error)) => {
                            let cut = StreamUpdate::Cut {
                                code: error.code(),
                                params: Params::new(),
                            };
                            send(cut).await;
                            return;
                        }
                        None => {
                            send(StreamUpdate::Ended).await;
                            return;
                        }
                    }
                }
            }
            LogOpen::WaitingToStart { reason } => {
                send(StreamUpdate::Waiting { reason }).await;
                tokio::time::sleep(WAIT_RETRY).await;
            }
            LogOpen::Failed { code, mut params } => {
                if code == Code::RbacForbidden {
                    let namespace = Some(log_request.namespace.as_str());
                    add_can_i(&mut params, "get", "", "pods", namespace, &session);
                    // `kubectl auth can-i` takes `pods/log` for a Pod named "log".
                    if let Some(command) = params.get_mut(param::COMMAND) {
                        command.push_str(" --subresource=log");
                    }
                }
                send(StreamUpdate::Failed { code, params }).await;
                return;
            }
            LogOpen::Interrupted { code, params } => {
                send(StreamUpdate::Cut { code, params }).await;
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use kd_api::detail::LogTarget;
    use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};

    use super::*;

    #[tokio::test]
    async fn a_log_task_waits_while_the_engine_thread_does_not_read() {
        let server = FakeApiServer::new();
        let mut response = FakeResponse::status(200).content_type("text/plain");
        for index in 0..200 {
            response = response.chunk(format!("2026-11-14T08:00:05Z line {index}\n"));
        }
        server.on(
            RouteMatch::get("/api/v1/namespaces/payments/pods/api-0/log"),
            response,
        );
        let request = StreamRequest {
            stream: 7,
            target: LogTarget {
                object: ObjectKey::namespaced(Kind::Pod, "payments", "api-0"),
                container: "app".to_string(),
                previous: false,
            },
            follow: true,
            start: kd_core::pod_logs::LogStart::Tail(1_000),
            resume: None,
        };
        let capacity = 2;
        let (news, mut received) = tokio::sync::mpsc::channel(capacity);
        let session = ClusterSession {
            transport: Arc::new(server),
            context: "kind-one".to_string(),
            user: None,
        };
        let task = tokio::spawn(run_stream(session, request, news));
        // The engine thread is busy: the task fills the channel, then waits.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while received.len() < capacity && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!task.is_finished(), "the task waits for room");
        assert_eq!(received.len(), capacity);
        // Once read, everything arrives, in order, the end last.
        let mut lines = 0;
        let mut last = None;
        while let Some((stream, update)) = received.recv().await {
            assert_eq!(stream, 7);
            if let StreamUpdate::Lines(batch) = &update {
                lines += batch.len();
            }
            last = Some(update);
        }
        assert_eq!(lines, 200);
        assert_eq!(last, Some(StreamUpdate::Ended));
    }
}
