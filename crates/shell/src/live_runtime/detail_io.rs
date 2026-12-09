//! The detail requests of the live host on the `kd-io` thread: the YAML GET and the log
//! stream.
//!
//! [`DetailTasks`] lives as long as one connected session: it runs at most one YAML
//! request and one log stream, each as a tokio task over the session transport. The
//! YAML answer goes to the engine thread as [`EngineInput::Detail`]; the news of the
//! log stream goes through a bounded channel ([`super::STREAM_NEWS_IN_FLIGHT`]): while
//! it is full the log task waits instead of reading more lines. A cancel
//! aborts the task (its connection closes); the end of the session aborts both and
//! tells the engine thread (the stream is cut, the YAML request fails offline). Outside
//! a session, [`refuse`] answers at once with `detail.offline`.
//!
//! - YAML: a Secret is read with a metadata-only GET (`watch::get_metadata`: one media
//!   type, `Content-Type` and `kind` checked, a full body refused); any other kind with
//!   one plain GET (`watch::get_object`). The text is built by `kd_core::yaml`, which
//!   skips while reading what the tab never shows (annotation values outside the
//!   allowlist, `managedFields`, the data of a Secret, store provider values); the raw
//!   body is dropped right after, and the text is never stored.
//! - Logs: `kd_core::pod_logs`; a container not started yet is asked again every
//!   [`WAIT_RETRY`]; a resumed stream drops the lines already received.

use std::sync::Arc;
use std::time::Duration;

use crossbeam_channel::Sender;
use kd_api::codes::param;
use kd_api::{Code, Kind, ObjectKey, Params};
use kd_core::live::{ApiTransport, HasCode, ResourceSpec, params_of};
use kd_core::pod_logs::{LogOpen, LogRequest, ResumeFilter, open_logs};
use kd_core::watch::{GetOutcome, get_metadata, get_object};
use kd_core::yaml::{MAX_YAML_SOURCE_BYTES, object_yaml_from_json};
use tokio::task::AbortHandle;

use super::{EngineInput, StreamNews};
use crate::detail::{DetailAction, DetailInput, StreamRequest, StreamUpdate, YamlOutcome};

/// How often a container that has not started is asked again.
const WAIT_RETRY: Duration = Duration::from_secs(2);

/// The detail requests of one connected session.
pub(super) struct DetailTasks {
    transport: Arc<dyn ApiTransport>,
    inputs: Sender<EngineInput>,
    /// The bounded channel of the log stream news.
    stream_news: tokio::sync::mpsc::Sender<StreamNews>,
    /// The ESO version served, for the YAML of ESO objects.
    eso_version: Option<String>,
    yaml: Option<(u64, ObjectKey, AbortHandle)>,
    stream: Option<(u64, AbortHandle)>,
}

impl DetailTasks {
    /// No request yet.
    pub(super) fn new(
        transport: Arc<dyn ApiTransport>,
        inputs: Sender<EngineInput>,
        stream_news: tokio::sync::mpsc::Sender<StreamNews>,
        eso_version: Option<String>,
    ) -> Self {
        DetailTasks {
            transport,
            inputs,
            stream_news,
            eso_version,
            yaml: None,
            stream: None,
        }
    }

    /// Does one action of the engine thread.
    pub(super) fn execute(&mut self, action: DetailAction) {
        match action {
            DetailAction::FetchYaml { request, key } => {
                self.abort_yaml();
                let transport = Arc::clone(&self.transport);
                let inputs = self.inputs.clone();
                let eso_version = self.eso_version.clone();
                let task_key = key.clone();
                let task = tokio::spawn(async move {
                    let outcome = fetch_yaml(&*transport, &task_key, eso_version.as_deref()).await;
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
                self.abort_stream();
                let stream = request.stream;
                let transport = Arc::clone(&self.transport);
                let news = self.stream_news.clone();
                let task = tokio::spawn(run_stream(transport, request, news));
                self.stream = Some((stream, task.abort_handle()));
            }
            DetailAction::CancelStream => self.abort_stream(),
        }
    }

    fn abort_yaml(&mut self) {
        if let Some((_, _, task)) = self.yaml.take() {
            task.abort();
        }
    }

    fn abort_stream(&mut self) {
        if let Some((_, task)) = self.stream.take() {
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
        if let Some((stream, task)) = self.stream.take()
            && !task.is_finished()
        {
            task.abort();
            let update = StreamUpdate::Cut { code };
            let _ = self
                .inputs
                .send(EngineInput::Detail(DetailInput::Stream { stream, update }));
        }
    }
}

impl Drop for DetailTasks {
    fn drop(&mut self) {
        self.abort_yaml();
        self.abort_stream();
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
        DetailAction::CancelYaml | DetailAction::CancelStream => return,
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
    let scope_params = || {
        params_of([
            (param::KIND, Some(key.kind.as_str().to_string())),
            (param::NAMESPACE, key.namespace.clone()),
        ])
    };
    let Some(resource) = resource_of(key.kind, eso_version) else {
        return YamlOutcome::Failed {
            code: Code::WatchError,
            params: scope_params(),
        };
    };
    let namespace = key.namespace.as_deref();
    // A Secret is read in metadata form only, never in full.
    let outcome = if key.kind == Kind::Secret {
        get_metadata(transport, &resource, namespace, &key.name).await
    } else {
        get_object(
            transport,
            &resource,
            namespace,
            &key.name,
            MAX_YAML_SOURCE_BYTES,
        )
        .await
    };
    match outcome {
        GetOutcome::Found(raw) => {
            let text = object_yaml_from_json(key.kind, raw.json());
            // The raw body is not kept once read.
            drop(raw);
            match text {
                Some(text) => YamlOutcome::Ready {
                    text,
                    metadata_only: key.kind == Kind::Secret,
                },
                None => YamlOutcome::Failed {
                    code: Code::WatchError,
                    params: scope_params(),
                },
            }
        }
        GetOutcome::Absent => YamlOutcome::Failed {
            code: Code::DetailNotFound,
            params: params_of([
                (param::KIND, Some(key.kind.as_str().to_string())),
                (param::NAMESPACE, key.namespace.clone()),
                (param::NAME, Some(key.name.clone())),
            ]),
        },
        GetOutcome::Forbidden => {
            let mut params = scope_params();
            params.insert(param::VERB.to_string(), "get".to_string());
            params.insert(param::RESOURCE.to_string(), resource.plural.clone());
            YamlOutcome::Failed {
                code: Code::RbacForbidden,
                params,
            }
        }
        GetOutcome::Failed(failure) => YamlOutcome::Failed {
            code: failure.code,
            params: scope_params(),
        },
    }
}

/// Runs one log stream until it ends, fails or is aborted. Each piece of news waits for
/// room in the bounded `news` channel.
async fn run_stream(
    transport: Arc<dyn ApiTransport>,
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
        namespace: request.target.pod.namespace.clone().unwrap_or_default(),
        pod: request.target.pod.name.clone(),
        container: request.target.container.clone(),
        previous: request.target.previous,
        follow: request.follow,
        start: request.start,
    };
    let mut filter = request.resume.map(ResumeFilter::new);
    loop {
        match open_logs(&*transport, &log_request).await {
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
                            send(StreamUpdate::Cut { code: error.code() }).await;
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
            LogOpen::Failed { code, params } => {
                send(StreamUpdate::Failed { code, params }).await;
                return;
            }
            LogOpen::Interrupted { code } => {
                send(StreamUpdate::Cut { code }).await;
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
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
                pod: ObjectKey::namespaced(Kind::Pod, "payments", "api-0"),
                container: "app".to_string(),
                previous: false,
            },
            follow: true,
            start: kd_core::pod_logs::LogStart::Tail(1_000),
            resume: None,
        };
        let capacity = 2;
        let (news, mut received) = tokio::sync::mpsc::channel(capacity);
        let task = tokio::spawn(run_stream(Arc::new(server), request, news));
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
