//! The generic browser of the live host on the `kd-io` thread: discovery,
//! the `Table` list and watch of each running table, the GET of a generic detail, the Events
//! of the object of any detail and the YAML of an object of a generic kind.
//!
//! [`KindTasks`] lives as long as one connected session. Each table runs as one tokio
//! task ([`kd_core::resources::run_table`]) whose feeds go to the engine thread as
//! [`EngineInput::Kinds`]; stopping a table aborts its task (its connection closes).
//! The end of the session aborts everything; the engine thread starts the tables again
//! on the next session.

use std::collections::BTreeMap;
use std::sync::Arc;

use crossbeam_channel::Sender;
use kd_api::codes::param;
use kd_api::resources::ResourceKind;
use kd_api::{Code, Kind, ObjectKey};
use kd_core::helm::{ContentOutcome, read_content};
use kd_core::live::{ApiTransport, params_of};
use kd_core::overview::ServedCrds;
use kd_core::resources::{
    ObjectEvents, ObjectOutcome, fetch_object, read_events, read_events_of, run_table,
};
use kd_core::usage::MetricsServed;
use kd_core::yaml::yaml_tab_with_base;
use tokio::sync::{Notify, mpsc, watch};
use tokio::task::AbortHandle;

use super::detail_io::add_yaml_check;
use super::discovery::follow_kinds;
use super::secret_values_io::add_can_i;
use super::{ClusterSession, EngineInput};
use crate::detail::{DetailInput, YamlOutcome};
use crate::helm_content::ReleaseInput;
use crate::kinds::{KindAction, KindInput, TableRef, WhyRead};

/// The generic browser requests of one connected session.
pub(super) struct KindTasks {
    session: ClusterSession,
    inputs: Sender<EngineInput>,
    tables: BTreeMap<TableRef, (AbortHandle, Arc<Notify>)>,
    detail: Option<AbortHandle>,
    /// The read of the Events of the detail of the engine.
    events: Option<AbortHandle>,
    yaml: Option<AbortHandle>,
    /// The read of the content of a Helm release.
    release: Option<AbortHandle>,
    /// What reads the kinds the cluster serves, and how it is asked to read them again.
    discovery: AbortHandle,
    read_kinds: mpsc::UnboundedSender<WhyRead>,
}

impl KindTasks {
    /// The tasks of a session; discovery starts at once ([`follow_kinds`]).
    pub(super) fn new(
        session: ClusterSession,
        inputs: Sender<EngineInput>,
        served: ServedCrds,
        metrics: watch::Sender<MetricsServed>,
    ) -> Self {
        let (read_kinds, asks) = mpsc::unbounded_channel();
        let discovery = tokio::spawn(follow_kinds(
            Arc::clone(&session.transport),
            inputs.clone(),
            served,
            metrics,
            asks,
        ))
        .abort_handle();
        KindTasks {
            session,
            inputs,
            tables: BTreeMap::new(),
            detail: None,
            events: None,
            yaml: None,
            release: None,
            discovery,
            read_kinds,
        }
    }

    /// Does one action of the engine thread.
    pub(super) fn execute(&mut self, action: KindAction) {
        match action {
            KindAction::Start { table, kind } => self.start(table, kind),
            KindAction::Stop { table } => {
                if let Some((task, _)) = self.tables.remove(&table) {
                    task.abort();
                }
            }
            KindAction::Refresh { table } => {
                if let Some((_, refresh)) = self.tables.get(&table) {
                    refresh.notify_one();
                }
            }
            KindAction::FetchDetail { request, kind, key } => {
                if let Some(task) = self.detail.take() {
                    task.abort();
                }
                let transport = Arc::clone(&self.session.transport);
                let inputs = self.inputs.clone();
                let task = tokio::spawn(async move {
                    let outcome = fetch_object(&*transport, &kind, &key).await;
                    let uid = match &outcome {
                        ObjectOutcome::Found(object) => {
                            object.pointer("/metadata/uid").and_then(|uid| uid.as_str())
                        }
                        _ => None,
                    };
                    let events = match uid {
                        Some(uid) => read_events_of(&*transport, &key, uid).await,
                        None => ObjectEvents::default(),
                    };
                    let _ = inputs.send(EngineInput::Kinds(KindInput::Detail {
                        request,
                        outcome,
                        events,
                    }));
                });
                self.detail = Some(task.abort_handle());
            }
            KindAction::FetchEvents(ask) => {
                if let Some(task) = self.events.take() {
                    task.abort();
                }
                let transport = Arc::clone(&self.session.transport);
                let inputs = self.inputs.clone();
                let task = tokio::spawn(async move {
                    let read = read_events(&*transport, &ask.uid, ask.namespace.as_deref()).await;
                    let _ = inputs.send(EngineInput::DetailEvents { ask, read });
                });
                self.events = Some(task.abort_handle());
            }
            KindAction::FetchYaml { request, kind, key } => {
                if let Some(task) = self.yaml.take() {
                    task.abort();
                }
                let session = self.session.clone();
                let inputs = self.inputs.clone();
                let task = tokio::spawn(async move {
                    let mut outcome = fetch_yaml(&*session.transport, &kind, &key).await;
                    add_yaml_check(&mut outcome, &kind.group, &kind.plural, &key, &session);
                    let _ = inputs.send(EngineInput::Detail(DetailInput::Yaml {
                        request,
                        key,
                        outcome,
                    }));
                });
                self.yaml = Some(task.abort_handle());
            }
            KindAction::ReadRelease {
                id,
                release,
                revision,
            } => {
                self.cancel_release();
                let session = self.session.clone();
                let inputs = self.inputs.clone();
                let task = tokio::spawn(async move {
                    let mut outcome = read_content(&*session.transport, &release, revision).await;
                    if let ContentOutcome::Failed { code, params } = &mut outcome
                        && *code == Code::RevealForbidden
                        && let Some(namespace) = &release.namespace
                    {
                        add_can_i(params, namespace, &session);
                    }
                    // One line: what happened, never a name nor a text.
                    let said = match &outcome {
                        ContentOutcome::Read(_) => "read",
                        ContentOutcome::Failed { code, .. } => code.as_str(),
                    };
                    tracing::debug!(outcome = %said, "helm release read");
                    let _ = inputs.send(EngineInput::ReleaseContent(ReleaseInput { id, outcome }));
                });
                self.release = Some(task.abort_handle());
            }
            KindAction::CancelRelease => self.cancel_release(),
            KindAction::ReadKinds(why) => {
                let _ = self.read_kinds.send(why);
            }
        }
    }

    /// Aborts the read of a content in flight (its answer never comes).
    fn cancel_release(&mut self) {
        if let Some(task) = self.release.take() {
            task.abort();
        }
    }

    fn start(&mut self, table: TableRef, kind: ResourceKind) {
        if let Some((task, _)) = self.tables.remove(&table) {
            task.abort();
        }
        let refresh = Arc::new(Notify::new());
        let inputs = self.inputs.clone();
        let feed_table = table.clone();
        let task = tokio::spawn(run_table(
            Arc::clone(&self.session.transport),
            kind,
            table.namespace.clone(),
            move |feed| {
                let _ = inputs.send(EngineInput::Kinds(KindInput::Feed {
                    table: feed_table.clone(),
                    feed,
                }));
            },
            Arc::clone(&refresh),
        ));
        self.tables.insert(table, (task.abort_handle(), refresh));
    }
}

impl Drop for KindTasks {
    fn drop(&mut self) {
        for (task, _) in self.tables.values() {
            task.abort();
        }
        self.cancel_release();
        self.discovery.abort();
        let reads = [self.detail.take(), self.events.take(), self.yaml.take()];
        for task in reads.into_iter().flatten() {
            task.abort();
        }
    }
}

/// The YAML of an object of the generic browser: the sanitized object of its GET, as
/// text. A Secret is read like the one of the engine's detail
/// ([`super::detail_io::secret_yaml`]: one full GET, the held metadata on a 403; a
/// key that is not a readable Secret fails, it never falls through to `fetch_object`).
async fn fetch_yaml(
    transport: &dyn ApiTransport,
    kind: &ResourceKind,
    key: &ObjectKey,
) -> YamlOutcome {
    if key.kind == Kind::Secret || kind.is_secret() {
        return super::detail_io::secret_yaml(transport, key).await;
    }
    match fetch_object(transport, kind, key).await {
        ObjectOutcome::Found(object) => match yaml_tab_with_base(key.kind, &object.to_string()) {
            Some((text, base)) => YamlOutcome::Ready {
                text,
                metadata_only: false,
                base: Some(base),
            },
            None => YamlOutcome::Failed {
                code: Code::ReadFailed,
                params: params_of([
                    (param::KIND, Some(kind.name.clone())),
                    (param::NAMESPACE, key.namespace.clone()),
                    (param::NAME, Some(key.name.clone())),
                ]),
            },
        },
        ObjectOutcome::Absent => YamlOutcome::Failed {
            code: Code::DetailNotFound,
            params: params_of([
                (param::NAMESPACE, key.namespace.clone()),
                (param::NAME, Some(key.name.clone())),
            ]),
        },
        ObjectOutcome::Forbidden(params) => YamlOutcome::Failed {
            code: Code::RbacForbidden,
            params,
        },
        ObjectOutcome::Failed(code, params) => YamlOutcome::Failed { code, params },
    }
}

/// Serves the Namespaces `names` on `server` (tests and the UI testkit) as the host
/// keeps them for the namespace token: a `Table` with the metadata of each Namespace
/// (`includeObject=Metadata`, as the generic browser lists a kind), and their watch,
/// which stays open.
#[cfg(any(test, feature = "testkit"))]
pub(crate) fn serve_namespaces<S: AsRef<str>>(
    server: &kd_core::live::fake::FakeApiServer,
    names: impl IntoIterator<Item = S>,
) {
    use kd_core::live::fake::{FakeResponse, RouteMatch};
    let path = "/api/v1/namespaces";
    // Registered first: a watch carries `includeObject` too, and routes match in order.
    server.always(
        RouteMatch::get(path).query("watch", "true"),
        FakeResponse::watch().then_hang(),
    );
    let rows: Vec<serde_json::Value> = names
        .into_iter()
        .enumerate()
        .map(|(index, name)| {
            let name = name.as_ref();
            serde_json::json!({
                "cells": [name, "Active", "5d"],
                "object": {
                    "kind": "PartialObjectMetadata",
                    "apiVersion": "meta.k8s.io/v1",
                    "metadata": {
                        "name": name,
                        "uid": format!("00000000-0000-4000-8000-0000000c{index:04}"),
                        "resourceVersion": "100",
                        "creationTimestamp": "2026-01-01T00:00:00Z",
                    },
                },
            })
        })
        .collect();
    let table = serde_json::json!({
        "kind": "Table",
        "apiVersion": "meta.k8s.io/v1",
        "metadata": {"resourceVersion": "100"},
        "columnDefinitions": [
            {"name": "Name", "type": "string", "format": "name", "priority": 0},
            {"name": "Status", "type": "string", "priority": 0},
            {"name": "Age", "type": "string", "priority": 0},
        ],
        "rows": rows,
    });
    server.always(
        RouteMatch::get(path).query("includeObject", "Metadata"),
        FakeResponse::json(200, &table.to_string()),
    );
}

/// Serves the aggregated discovery of a small cluster on `server` (tests and the UI
/// testkit): the core kinds, Deployments, and External Secrets when `eso`.
#[cfg(feature = "testkit")]
pub(crate) fn serve_discovery(server: &kd_core::live::fake::FakeApiServer, eso: bool) {
    serve_discovery_with(server, eso, false);
}

/// [`serve_discovery`], with the Argo CD Applications and the cert-manager Certificates
/// when `crds`.
#[cfg(any(test, feature = "testkit"))]
pub(crate) fn serve_discovery_with(
    server: &kd_core::live::fake::FakeApiServer,
    eso: bool,
    crds: bool,
) {
    use kd_core::live::fake::{FakeResponse, RouteMatch};
    let resource = |plural: &str, kind: &str, scope: &str| {
        serde_json::json!({"resource": plural, "responseKind": {"kind": kind},
            "scope": scope, "verbs": ["get", "list", "watch"]})
    };
    let core = serde_json::json!({"kind": "APIGroupDiscoveryList", "items": [
        {"metadata": {}, "versions": [{"version": "v1", "resources": [
            resource("pods", "Pod", "Namespaced"),
            resource("secrets", "Secret", "Namespaced"),
            resource("configmaps", "ConfigMap", "Namespaced"),
            resource("events", "Event", "Namespaced"),
            resource("nodes", "Node", "Cluster"),
            resource("namespaces", "Namespace", "Cluster"),
        ]}]}
    ]});
    let mut groups = vec![
        serde_json::json!({"metadata": {"name": "apps"}, "versions": [
            {"version": "v1", "resources": [resource("deployments", "Deployment", "Namespaced")]}
        ]}),
    ];
    if eso {
        groups.push(
            serde_json::json!({"metadata": {"name": "external-secrets.io"}, "versions": [
                {"version": "v1", "resources": [
                    resource("externalsecrets", "ExternalSecret", "Namespaced"),
                    resource("secretstores", "SecretStore", "Namespaced"),
                    resource("clustersecretstores", "ClusterSecretStore", "Cluster"),
                ]}
            ]}),
        );
    }
    if crds {
        groups.push(
            serde_json::json!({"metadata": {"name": "argoproj.io"}, "versions": [
                {"version": "v1alpha1", "resources": [
                    resource("applications", "Application", "Namespaced"),
                    resource("analysisruns", "AnalysisRun", "Namespaced"),
                    resource("rollouts", "Rollout", "Namespaced"),
                ]}
            ]}),
        );
        groups.push(
            serde_json::json!({"metadata": {"name": "cert-manager.io"}, "versions": [
                {"version": "v1", "resources": [
                    resource("certificates", "Certificate", "Namespaced"),
                ]}
            ]}),
        );
    }
    let apis = serde_json::json!({"kind": "APIGroupDiscoveryList", "items": groups});
    server.always(
        RouteMatch::get("/api"),
        FakeResponse::json(200, &core.to_string()),
    );
    server.always(
        RouteMatch::get("/apis"),
        FakeResponse::json(200, &apis.to_string()),
    );
}
