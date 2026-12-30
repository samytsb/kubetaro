//! The detail view of one object, built from the state of the engine: no
//! request to the cluster.
//!
//! [`detail_view`] reads the object of a key and gives the header (kind, name, status,
//! freshness), the metadata, the "Résumé" tab (conditions and containers of a Pod,
//! conditions and refresh fields of an ESO object, key names of a Secret or a
//! ConfigMap) and the Events about the object that the engine keeps. It depends only on
//! [`crate::model`] and `kd-api`.
//!
//! The containers of a Pod come in the order of the container selector of the logs:
//! init containers (sidecars marked), regular containers, ephemeral containers.
//! [`default_log_container`] picks the container the logs open on, and
//! [`ContainerView::previous_by_default`] is on when a container restarted and waits.

use std::collections::BTreeMap;
use std::ops::Bound;

use kd_api::detail::{
    ConditionState, ConditionView, ContainerRole, ContainerStateView, ContainerView, DetailEvent,
    DetailEventType, DetailHeader, DetailPresence, DetailStatus, DetailSummary, DetailView,
    EventsRead, ExternalSecretSummary, KeyList, KeysSummary, LastTerminatedView, MAX_CONSUMERS,
    MetadataView, OwnerView, PodReference, PodSummary, PortView, StoreSummary,
};
use kd_api::rows::{EsoSyncState, Severity, StoreRefRow};
use kd_api::{Code, Kind, ObjectKey, UnixMillis};

use crate::chain::crash_loop_until;
use crate::model::condition::{Condition, ConditionStatus, find_condition};
use crate::model::eso::{StoreKind, StoreRef};
use crate::model::event::EventType;
use crate::model::pod::{ContainerSpec, ContainerState, ContainerStatus, RefKind};
use crate::model::{EventCompact, KeyNames, Meta, Pod, State, display_status, sync_state};
use crate::resources::tabs_of;

/// The detail of `key` at `now`, from `state`. An object that is not in the state gives
/// an empty view with [`DetailPresence::NotFound`].
pub fn detail_view(state: &State, key: &ObjectKey, now: UnixMillis) -> DetailView {
    let found = summary_of(state, key, now);
    let presence = if found.is_some() {
        DetailPresence::Present
    } else {
        DetailPresence::NotFound
    };
    let (meta, status, summary) = found.unwrap_or((None, DetailStatus::None, DetailSummary::Empty));
    let metadata = meta.map(metadata_view).unwrap_or_default();
    let tabs = tabs_of(key.kind, fails(&status, &summary), &metadata);
    DetailView {
        key: key.clone(),
        presence,
        header: DetailHeader {
            kind: key.kind,
            namespace: key.namespace.clone(),
            name: key.name.clone(),
            status,
            freshness: state.freshness_for(key.kind, key.namespace.as_deref()),
        },
        metadata,
        summary,
        events: state.events_for(key).into_iter().map(event_view).collect(),
        events_read: if state.events_refused(key.namespace.as_deref()) {
            EventsRead::Failed {
                code: Code::RbacForbidden,
            }
        } else {
            EventsRead::NotYet
        },
        tabs,
        computed_at: now,
    }
}

/// Whether the object fails: a failing Pod, or one that runs between two crashes, an
/// ExternalSecret whose `Ready` is false. Its Why tab shows only then
/// ([`DetailTab::for_object`]).
fn fails(status: &DetailStatus, summary: &DetailSummary) -> bool {
    if let DetailSummary::Pod(pod) = summary
        && pod.crash_loop_until.is_some()
    {
        return true;
    }
    match status {
        DetailStatus::Pod { severity, .. } => *severity == Severity::Failing,
        DetailStatus::ExternalSecret { state } => *state == EsoSyncState::Failing,
        _ => false,
    }
}

/// The metadata, status and summary of the object of `key`, `None` when it is not in
/// the state.
fn summary_of<'s>(
    state: &'s State,
    key: &ObjectKey,
    now: UnixMillis,
) -> Option<(Option<&'s Meta>, DetailStatus, DetailSummary)> {
    match key.kind {
        Kind::Pod => {
            let pod = state.pods.get(key)?;
            let display = display_status(pod);
            let mut summary = pod_summary(state, key, pod);
            summary.crash_loop_until = crash_loop_until(state, pod, display.severity, now);
            let status = DetailStatus::Pod {
                status: display.status,
                severity: display.severity,
                ready: display.ready,
                restarts: display.restarts,
            };
            Some((Some(&pod.meta), status, DetailSummary::Pod(summary)))
        }
        Kind::ExternalSecret => {
            let external_secret = state.external_secrets.get(key)?;
            let status = DetailStatus::ExternalSecret {
                state: sync_state(external_secret, now),
            };
            let summary = ExternalSecretSummary {
                conditions: conditions(&external_secret.status.conditions),
                store: external_secret.main_store().map(|store| StoreRefRow {
                    kind: store.kind.as_str().to_string(),
                    name: store.name.to_string(),
                }),
                target_secret: external_secret.target_secret_name().to_string(),
                refresh_interval_ms: external_secret.expected_interval_ms(),
                refresh_time: external_secret.status.refresh_time,
                data_keys: external_secret
                    .data
                    .iter()
                    .map(|entry| entry.secret_key.to_string())
                    .collect(),
                has_data_from: !external_secret.data_from.is_empty(),
                has_template: external_secret.has_template,
                consumers: Vec::new(),
                consumer_count: 0,
            };
            let (consumers, consumer_count) = secret_consumers(
                state,
                key.namespace.as_deref(),
                external_secret.target_secret_name().as_str(),
            );
            let summary = ExternalSecretSummary {
                consumers,
                consumer_count,
                ..summary
            };
            Some((
                Some(&external_secret.meta),
                status,
                DetailSummary::ExternalSecret(summary),
            ))
        }
        Kind::SecretStore | Kind::ClusterSecretStore => {
            let store = state.secret_stores.get(key)?;
            let ready = find_condition(&store.conditions, "Ready")
                .map_or(ConditionState::Unknown, |ready| {
                    condition_state(&ready.status)
                });
            let (readers, reader_count) = store_readers(state, key);
            let summary = StoreSummary {
                conditions: conditions(&store.conditions),
                provider: store.provider.as_ref().map(|provider| provider.to_string()),
                readers,
                reader_count,
            };
            Some((
                Some(&store.meta),
                DetailStatus::Store { ready },
                DetailSummary::Store(summary),
            ))
        }
        Kind::Secret => {
            let secret = state.secrets.get(key)?;
            let summary = KeysSummary {
                keys: key_list(&secret.keys),
            };
            Some((
                Some(&secret.meta),
                DetailStatus::None,
                DetailSummary::Keys(summary),
            ))
        }
        Kind::ConfigMap => {
            let config_map = state.config_maps.get(key)?;
            let summary = KeysSummary {
                keys: key_list(&config_map.keys),
            };
            Some((
                Some(&config_map.meta),
                DetailStatus::None,
                DetailSummary::Keys(summary),
            ))
        }
        Kind::Event => {
            let event = state.events.get(key)?;
            Some((Some(&event.meta), DetailStatus::None, DetailSummary::Other))
        }
        // Owners are not watched: only their name is known.
        Kind::Owner | Kind::Resource(_) => None,
    }
}

/// The summary of a Pod: its state, its containers, and what its spec references
/// (the Secrets and ConfigMaps, with the ExternalSecret the core holds for a Secret, and
/// its ServiceAccount), all read from the state: no request.
fn pod_summary(state: &State, key: &ObjectKey, pod: &Pod) -> PodSummary {
    let containers = container_views(pod);
    let producers = key
        .namespace
        .as_deref()
        .map(|namespace| secret_producers(state, namespace))
        .unwrap_or_default();
    let references = pod_references(pod)
        .into_iter()
        .map(|(kind, name)| PodReference {
            produced_by: (kind == Kind::Secret)
                .then(|| producers.get(name.as_str()).cloned())
                .flatten(),
            kind,
            name,
        })
        .collect();
    PodSummary {
        phase: pod.phase.as_ref().map(|phase| phase.as_str().to_string()),
        reason: pod.reason.as_ref().map(|reason| reason.to_string()),
        node: pod.node_name.as_ref().map(|node| node.to_string()),
        conditions: conditions(&pod.conditions),
        default_container: default_log_container(&containers),
        containers,
        references,
        service_account: pod
            .service_account
            .as_ref()
            .map(|account| account.to_string()),
        meters: pod.meters(),
        crash_loop_until: None,
    }
}

/// The Secrets and ConfigMaps `pod` references, once each, in the order of the spec:
/// `env[].valueFrom` and `envFrom` of every container, then the volumes, then
/// `imagePullSecrets`.
pub fn pod_references(pod: &Pod) -> Vec<(Kind, String)> {
    let kind_of = |kind: RefKind| match kind {
        RefKind::Secret => Kind::Secret,
        RefKind::ConfigMap => Kind::ConfigMap,
    };
    let mut found: Vec<(Kind, String)> = Vec::new();
    let mut add = |kind: Kind, name: &str| {
        if !name.is_empty()
            && !found
                .iter()
                .any(|(seen, seen_name)| *seen == kind && seen_name == name)
        {
            found.push((kind, name.to_string()));
        }
    };
    for container in pod.all_containers() {
        for reference in &container.env_key_refs {
            add(kind_of(reference.kind), reference.name.as_str());
        }
        for reference in &container.env_from {
            add(kind_of(reference.kind), reference.name.as_str());
        }
    }
    for volume in &pod.volumes {
        add(kind_of(volume.kind), volume.name.as_str());
    }
    for secret in &pod.image_pull_secrets {
        add(Kind::Secret, secret.as_str());
    }
    found
}

/// The keys of `kind` in `namespace`, in name order (a range of the map, not a walk).
fn in_namespace<'s, V>(
    map: &'s BTreeMap<ObjectKey, V>,
    kind: Kind,
    namespace: &str,
) -> impl Iterator<Item = (&'s ObjectKey, &'s V)> {
    let start = ObjectKey::namespaced(kind, namespace, "");
    let namespace = namespace.to_string();
    map.range((Bound::Included(start), Bound::Unbounded))
        .take_while(move |(key, _)| {
            key.kind == kind && key.namespace.as_deref() == Some(namespace.as_str())
        })
}

/// The ExternalSecrets of `namespace` by the Secret they write (the first by name when
/// several write the same one).
fn secret_producers<'s>(state: &'s State, namespace: &str) -> BTreeMap<&'s str, String> {
    let mut producers = BTreeMap::new();
    for (key, external_secret) in
        in_namespace(&state.external_secrets, Kind::ExternalSecret, namespace)
    {
        producers
            .entry(external_secret.target_secret_name().as_str())
            .or_insert_with(|| key.name.clone());
    }
    producers
}

/// Whether `pod` references the Secret `secret` of its namespace.
pub(crate) fn uses_secret(pod: &Pod, secret: &str) -> bool {
    pod_references(pod)
        .iter()
        .any(|(kind, name)| *kind == Kind::Secret && name == secret)
}

/// The Pods of `namespace` that reference the Secret `secret`: the first
/// [`MAX_CONSUMERS`] names and how many in all.
fn secret_consumers(state: &State, namespace: Option<&str>, secret: &str) -> (Vec<String>, u32) {
    let Some(namespace) = namespace else {
        return (Vec::new(), 0);
    };
    let mut names = Vec::new();
    let mut count: u32 = 0;
    for (key, pod) in in_namespace(&state.pods, Kind::Pod, namespace) {
        if uses_secret(pod, secret) {
            count = count.saturating_add(1);
            if names.len() < MAX_CONSUMERS {
                names.push(key.name.clone());
            }
        }
    }
    (names, count)
}

/// The ExternalSecrets that read from the store `store`, by `spec.secretStoreRef` or by an entry
/// with its own store: the first [`MAX_CONSUMERS`] and how many in all.
fn store_readers(state: &State, store: &ObjectKey) -> (Vec<ObjectKey>, u32) {
    let is_store = |namespace: Option<&str>, named: &StoreRef| {
        named.name.as_str() == store.name
            && match named.kind {
                StoreKind::SecretStore => {
                    store.kind == Kind::SecretStore && namespace == store.namespace.as_deref()
                }
                StoreKind::ClusterSecretStore => store.kind == Kind::ClusterSecretStore,
                StoreKind::Other(_) => false,
            }
    };
    let mut readers = Vec::new();
    let mut count: u32 = 0;
    for (key, external_secret) in &state.external_secrets {
        let entries = external_secret.data.iter().map(|entry| &entry.source_ref);
        let entries = entries.chain(
            external_secret
                .data_from
                .iter()
                .map(|from| &from.source_ref),
        );
        let mut named = external_secret
            .main_store()
            .into_iter()
            .chain(entries.filter_map(|source| source.as_ref()?.store_ref.as_ref()));
        if named.any(|named| is_store(key.namespace.as_deref(), named)) {
            count = count.saturating_add(1);
            if readers.len() < MAX_CONSUMERS {
                readers.push(key.clone());
            }
        }
    }
    (readers, count)
}

/// Every container of a Pod: init containers (sidecars marked), regular containers,
/// then ephemeral containers.
pub fn container_views(pod: &Pod) -> Vec<ContainerView> {
    let init = pod.init_containers.iter().map(|spec| {
        let role = if spec.is_restartable_init() {
            ContainerRole::Sidecar
        } else {
            ContainerRole::Init
        };
        container_view(spec, role, find_status(&pod.init_container_statuses, spec))
    });
    let regular = pod.containers.iter().map(|spec| {
        container_view(
            spec,
            ContainerRole::Regular,
            find_status(&pod.container_statuses, spec),
        )
    });
    let ephemeral = pod.ephemeral_containers.iter().map(|spec| {
        container_view(
            spec,
            ContainerRole::Ephemeral,
            find_status(&pod.ephemeral_container_statuses, spec),
        )
    });
    init.chain(regular).chain(ephemeral).collect()
}

/// The container the logs open on: the first that is not ready, among the
/// init containers that did not complete (a running or waiting init container, a
/// sidecar that is not ready) and the regular containers; the first regular container
/// when every one is ready; `None` for a Pod without containers.
pub fn default_log_container(containers: &[ContainerView]) -> Option<String> {
    let needs_attention = |container: &&ContainerView| match container.role {
        ContainerRole::Init => !is_completed(&container.state),
        ContainerRole::Sidecar | ContainerRole::Regular => !container.ready,
        ContainerRole::Ephemeral => false,
    };
    containers
        .iter()
        .find(needs_attention)
        .or_else(|| {
            containers
                .iter()
                .find(|container| container.role == ContainerRole::Regular)
        })
        .or_else(|| containers.first())
        .map(|container| container.name.clone())
}

/// Whether an init container ran to completion (terminated with exit code 0).
fn is_completed(state: &ContainerStateView) -> bool {
    matches!(state, ContainerStateView::Terminated { exit_code: 0, .. })
}

/// The status of the container of `spec` in `statuses`.
fn find_status<'p>(
    statuses: &'p [ContainerStatus],
    spec: &ContainerSpec,
) -> Option<&'p ContainerStatus> {
    statuses
        .iter()
        .find(|status| status.name.as_str() == spec.name.as_str())
}

/// One container with its status.
fn container_view(
    spec: &ContainerSpec,
    role: ContainerRole,
    status: Option<&ContainerStatus>,
) -> ContainerView {
    let state = status.map_or(ContainerStateView::Unknown, |status| {
        container_state(&status.state)
    });
    let restart_count = status.map_or(0, |status| status.restart_count);
    let waiting = matches!(state, ContainerStateView::Waiting { .. });
    ContainerView {
        name: spec.name.to_string(),
        role,
        ready: status.is_some_and(|status| status.ready),
        started: status.and_then(|status| status.started),
        restart_count,
        last_terminated: status
            .and_then(|status| status.last_terminated.as_ref())
            .map(|last| LastTerminatedView {
                reason: last.reason.as_ref().map(|reason| reason.to_string()),
                exit_code: last.exit_code,
                finished_at: last.finished_at,
            }),
        previous_by_default: restart_count > 0 && waiting,
        state,
        image: spec.image.as_ref().map(|image| image.to_string()),
        ports: spec
            .ports
            .iter()
            .map(|port| PortView {
                name: port.name.as_ref().map(|name| name.to_string()),
                port: port.port,
                target_port: None,
                protocol: port
                    .protocol
                    .as_ref()
                    .map_or_else(|| "TCP".to_string(), |protocol| protocol.to_string()),
                node_port: None,
                container: None,
            })
            .collect(),
        meters: spec.resources.meters(),
    }
}

/// The view of a container state.
fn container_state(state: &ContainerState) -> ContainerStateView {
    match state {
        ContainerState::Waiting { reason, message } => ContainerStateView::Waiting {
            reason: reason.as_ref().map(|reason| reason.to_string()),
            message: message.as_ref().map(|message| message.as_str().to_string()),
        },
        ContainerState::Running => ContainerStateView::Running,
        ContainerState::Terminated {
            reason,
            exit_code,
            signal,
        } => ContainerStateView::Terminated {
            reason: reason.as_ref().map(|reason| reason.to_string()),
            exit_code: *exit_code,
            signal: *signal,
        },
        ContainerState::Unknown => ContainerStateView::Unknown,
    }
}

/// The views of a list of conditions.
fn conditions(conditions: &[Condition]) -> Vec<ConditionView> {
    conditions
        .iter()
        .map(|condition| ConditionView {
            condition_type: condition.condition_type.to_string(),
            status: condition_state(&condition.status),
            reason: condition.reason.as_ref().map(|reason| reason.to_string()),
            message: condition
                .message
                .as_ref()
                .map(|message| message.as_str().to_string()),
            last_transition_at: condition.last_transition_at,
        })
        .collect()
}

/// The view of a condition status; a value other than `True` and `False` is unknown.
fn condition_state(status: &ConditionStatus) -> ConditionState {
    match status {
        ConditionStatus::True => ConditionState::True,
        ConditionStatus::False => ConditionState::False,
        ConditionStatus::Unknown | ConditionStatus::Other(_) => ConditionState::Unknown,
    }
}

/// The view of the key names of a Secret or a ConfigMap.
fn key_list(keys: &KeyNames) -> KeyList {
    match keys {
        KeyNames::Known(names) => {
            KeyList::Known(names.iter().map(|name| name.to_string()).collect())
        }
        KeyNames::Unknown => KeyList::Unknown,
    }
}

/// The metadata view of an object.
fn metadata_view(meta: &Meta) -> MetadataView {
    let pairs = |pairs: &crate::model::Pairs| -> Vec<(String, String)> {
        pairs
            .0
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
    };
    MetadataView {
        created_at: meta.created_at,
        deleting_at: meta.deleted_at,
        labels: pairs(&meta.labels),
        annotations: pairs(&meta.annotations),
        owner: meta.direct_owner().map(|owner| OwnerView {
            kind: owner.kind.to_string(),
            name: owner.name.to_string(),
        }),
    }
}

/// The view of one Event.
pub(crate) fn event_view(event: &EventCompact) -> DetailEvent {
    DetailEvent {
        event_type: match &event.event_type {
            EventType::Normal => DetailEventType::Normal,
            EventType::Warning => DetailEventType::Warning,
            EventType::Other(other) => DetailEventType::Other(other.to_string()),
        },
        reason: event.reason.as_ref().map(|reason| reason.to_string()),
        message: event
            .message
            .as_ref()
            .map(|message| message.as_str().to_string()),
        count: event.count,
        first_at: event.first_at,
        last_at: event.last_at,
    }
}

#[cfg(test)]
mod tests {
    use kd_api::Freshness;
    use kd_api::detail::DetailTab;

    use super::*;
    use crate::model::eso::{DataEntry, SourceRef};
    use crate::model::meta::OwnerRef;
    use crate::model::pod::LastTerminated;
    use crate::model::{ExternalSecret, SecretMeta, SecretStore, StoreScope, Sym};

    fn spec(name: &str) -> ContainerSpec {
        ContainerSpec {
            name: Sym::new(name),
            ..ContainerSpec::default()
        }
    }

    fn status(name: &str, ready: bool, restarts: u32, state: ContainerState) -> ContainerStatus {
        ContainerStatus {
            name: Sym::new(name),
            ready,
            started: Some(ready),
            restart_count: restarts,
            state,
            last_terminated: (restarts > 0).then(|| LastTerminated {
                reason: Some(Sym::new("Error")),
                exit_code: 1,
                finished_at: Some(5),
            }),
        }
    }

    fn waiting(reason: &str) -> ContainerState {
        ContainerState::Waiting {
            reason: Some(Sym::new(reason)),
            message: None,
        }
    }

    fn pod(name: &str) -> Pod {
        Pod {
            meta: Meta {
                name: Sym::new(name),
                namespace: Some(Sym::new("payments")),
                created_at: 1_000,
                owner_references: vec![OwnerRef {
                    kind: Sym::new("ReplicaSet"),
                    name: Sym::new("api-7d9f8c6b5"),
                    controller: true,
                    ..OwnerRef::default()
                }],
                ..Meta::default()
            },
            ..Pod::default()
        }
    }

    #[test]
    fn containers_come_in_selector_order_with_their_roles() {
        let mut pod = pod("api-0");
        let mut sidecar = spec("mesh");
        sidecar.restart_policy = Some(Sym::new("Always"));
        pod.init_containers = vec![spec("migrate"), sidecar];
        pod.containers = vec![spec("app"), spec("proxy")];
        pod.ephemeral_containers = vec![spec("debugger")];
        pod.init_container_statuses = vec![
            status(
                "migrate",
                false,
                0,
                ContainerState::Terminated {
                    reason: Some(Sym::new("Completed")),
                    exit_code: 0,
                    signal: 0,
                },
            ),
            status("mesh", true, 0, ContainerState::Running),
        ];
        pod.container_statuses = vec![
            status("app", true, 0, ContainerState::Running),
            status("proxy", false, 4, waiting("CrashLoopBackOff")),
        ];
        pod.ephemeral_container_statuses =
            vec![status("debugger", false, 0, ContainerState::Running)];
        let views = container_views(&pod);
        let roles: Vec<(&str, ContainerRole)> = views
            .iter()
            .map(|view| (view.name.as_str(), view.role))
            .collect();
        assert_eq!(
            roles,
            [
                ("migrate", ContainerRole::Init),
                ("mesh", ContainerRole::Sidecar),
                ("app", ContainerRole::Regular),
                ("proxy", ContainerRole::Regular),
                ("debugger", ContainerRole::Ephemeral),
            ]
        );
        // The completed init container is skipped: the crashing proxy is the default.
        assert_eq!(default_log_container(&views).as_deref(), Some("proxy"));
        let proxy = &views[3];
        assert!(proxy.previous_by_default);
        assert_eq!(proxy.restart_count, 4);
        assert!(!views[2].previous_by_default);
        assert_eq!(views[4].state, ContainerStateView::Running);
        // One just added has no status yet.
        pod.ephemeral_container_statuses.clear();
        assert_eq!(container_views(&pod)[4].state, ContainerStateView::Unknown);
    }

    #[test]
    fn container_ports_reach_the_view_with_tcp_as_the_default_protocol() {
        use crate::model::pod::ContainerPort;
        let mut pod = pod("api-0");
        let mut app = spec("app");
        app.ports = vec![
            ContainerPort {
                name: Some(Sym::new("http")),
                port: 8080,
                protocol: None,
            },
            ContainerPort {
                name: None,
                port: 5353,
                protocol: Some(Sym::new("UDP")),
            },
        ];
        pod.containers = vec![app];
        let views = container_views(&pod);
        let ports = &views[0].ports;
        assert_eq!(ports.len(), 2);
        assert_eq!(
            (
                ports[0].name.as_deref(),
                ports[0].port,
                ports[0].protocol.as_str()
            ),
            (Some("http"), 8080, "TCP")
        );
        assert!(ports[0].forwardable());
        assert_eq!((ports[1].port, ports[1].protocol.as_str()), (5353, "UDP"));
        assert!(!ports[1].forwardable());
        assert!(ports.iter().all(|port| port.container.is_none()));
    }

    #[test]
    fn a_running_init_container_or_a_ready_pod_choose_their_default() {
        let mut pod = pod("api-1");
        pod.init_containers = vec![spec("init-config")];
        pod.containers = vec![spec("app")];
        pod.init_container_statuses =
            vec![status("init-config", false, 0, ContainerState::Running)];
        pod.container_statuses = vec![status("app", false, 0, waiting("PodInitializing"))];
        assert_eq!(
            default_log_container(&container_views(&pod)).as_deref(),
            Some("init-config")
        );
        // Every container ready: the first regular container.
        let mut ready = self::pod("api-2");
        ready.containers = vec![spec("app"), spec("proxy")];
        ready.container_statuses = vec![
            status("app", true, 0, ContainerState::Running),
            status("proxy", true, 0, ContainerState::Running),
        ];
        assert_eq!(
            default_log_container(&container_views(&ready)).as_deref(),
            Some("app")
        );
        // A waiting container that never restarted has no previous instance.
        let mut fresh = self::pod("api-3");
        fresh.containers = vec![spec("app")];
        fresh.container_statuses = vec![status(
            "app",
            false,
            0,
            waiting("CreateContainerConfigError"),
        )];
        let views = container_views(&fresh);
        assert!(!views[0].previous_by_default);
        assert_eq!(default_log_container(&views).as_deref(), Some("app"));
    }

    #[test]
    fn a_pod_detail_has_its_header_summary_and_tabs() {
        let mut state = State::new();
        let mut api = pod("api-0");
        api.containers = vec![spec("app")];
        api.container_statuses = vec![status("app", false, 2, waiting("CrashLoopBackOff"))];
        let key = state.upsert_pod(api);
        state.set_freshness(
            kd_api::Scope {
                kind: Kind::Pod,
                namespace: None,
            },
            Freshness::Live,
        );
        let view = detail_view(&state, &key, 9_000);
        assert_eq!(view.presence, DetailPresence::Present);
        assert_eq!(view.header.freshness, Freshness::Live);
        assert_eq!(view.tabs, DetailTab::for_kind(Kind::Pod));
        let DetailStatus::Pod {
            status, restarts, ..
        } = &view.header.status
        else {
            panic!("a Pod status");
        };
        assert_eq!((status.as_str(), *restarts), ("CrashLoopBackOff", 2));
        let DetailSummary::Pod(summary) = &view.summary else {
            panic!("a Pod summary");
        };
        assert_eq!(summary.default_container.as_deref(), Some("app"));
        assert_eq!(
            view.metadata.owner,
            Some(OwnerView {
                kind: "ReplicaSet".to_string(),
                name: "api-7d9f8c6b5".to_string()
            })
        );
        assert_eq!(view.computed_at, 9_000);
        // A Pod whose container runs: no Why tab (it shows only while the object fails).
        let mut web = pod("web-0");
        web.containers = vec![spec("app")];
        web.container_statuses = vec![self::status("app", true, 0, ContainerState::Running)];
        let key = state.upsert_pod(web);
        let view = detail_view(&state, &key, 9_000);
        assert_eq!(
            view.tabs,
            [
                DetailTab::Overview,
                DetailTab::Events,
                DetailTab::Logs,
                DetailTab::Files,
                DetailTab::Yaml
            ]
        );
    }

    /// The kubelet starts the container again after each crash: the Why tab stays there for the
    /// last one, as in the "Why?", while the Status says what the cluster says.
    #[test]
    fn a_pod_that_runs_between_two_crashes_keeps_its_why_tab() {
        const MINUTE: i64 = 60_000;
        let view = |ready: bool, deleted: bool, now: UnixMillis| {
            let mut state = State::new();
            let mut api = pod("api-0");
            api.phase = Some(crate::model::pod::PodPhase::Running);
            api.containers = vec![spec("app")];
            api.container_statuses = vec![status("app", ready, 2, ContainerState::Running)];
            api.meta.deleted_at = deleted.then_some(now);
            let key = state.upsert_pod(api);
            detail_view(&state, &key, now)
        };
        let why = |view: &DetailView| view.tabs.contains(&DetailTab::Why);
        let running = view(false, false, 14 * MINUTE);
        let DetailStatus::Pod {
            status, severity, ..
        } = &running.header.status
        else {
            panic!("a Pod status");
        };
        assert_eq!((status.as_str(), *severity), ("Running", Severity::Warning));
        assert!(why(&running));
        assert!(!why(&view(false, false, 16 * MINUTE)), "an old crash");
        // Without a readiness probe it is ready at each run.
        assert!(why(&view(true, false, 14 * MINUTE)));
        assert!(!why(&view(true, false, 16 * MINUTE)), "an old crash");
        let leaving = view(false, true, 14 * MINUTE);
        assert_eq!(until(&leaving), None);
        assert_eq!(until(&running), Some(15 * MINUTE + 5));
    }

    /// The container ended with its Node: the kubelet said after it that the machine started
    /// again.
    #[test]
    fn a_pod_whose_node_restarted_is_in_no_crash_loop() {
        let view = |node: &str| {
            let mut state = State::new();
            let mut api = pod("api-0");
            api.phase = Some(crate::model::pod::PodPhase::Running);
            api.node_name = Some(Sym::new("worker-1"));
            api.containers = vec![spec("app")];
            api.container_statuses = vec![status("app", true, 2, ContainerState::Running)];
            let key = state.upsert_pod(api);
            let name = format!("{node}.18865a3b5d0f3a11");
            let mut event = crate::model::EventCompact::default();
            event.meta.name = Sym::new(&name);
            event.involved.kind = Sym::new("Node");
            event.involved.name = Sym::new(node);
            event.reason = Some(Sym::new("Rebooted"));
            event.first_at = Some(5);
            let at = ObjectKey::namespaced(Kind::Event, "default", &name);
            state.events.insert(at, event);
            detail_view(&state, &key, 60_000)
        };
        assert!(until(&view("worker-2")).is_some());
        let restarted = view("worker-1");
        assert_eq!(until(&restarted), None);
        assert!(!restarted.tabs.contains(&DetailTab::Why));
    }

    fn until(view: &DetailView) -> Option<UnixMillis> {
        match &view.summary {
            DetailSummary::Pod(summary) => summary.crash_loop_until,
            _ => None,
        }
    }

    /// Whatever its kind, and fine or not: what keeps it is one of its tabs.
    #[test]
    fn an_object_being_deleted_has_its_why_tab() {
        let mut state = State::new();
        let mut web = pod("web-0");
        web.containers = vec![spec("app")];
        web.container_statuses = vec![self::status("app", true, 0, ContainerState::Running)];
        web.meta.deleted_at = Some(8_000);
        let secret = SecretMeta {
            meta: Meta {
                name: Sym::new("tls"),
                namespace: Some(Sym::new("payments")),
                deleted_at: Some(8_000),
                ..Meta::default()
            },
            keys: KeyNames::Unknown,
        };
        for key in [state.upsert_pod(web), state.upsert_secret(secret)] {
            let view = detail_view(&state, &key, 9_000);
            assert_eq!(view.metadata.deleting_at, Some(8_000));
            assert_eq!(view.tabs[..2], [DetailTab::Overview, DetailTab::Why]);
        }
    }

    #[test]
    fn a_secret_shows_its_key_names_or_unknown_keys() {
        let mut state = State::new();
        let known = SecretMeta {
            meta: Meta {
                name: Sym::new("db-credentials"),
                namespace: Some(Sym::new("payments")),
                ..Meta::default()
            },
            keys: KeyNames::Known(vec![Sym::new("username")]),
        };
        let key = state.upsert_secret(known);
        let view = detail_view(&state, &key, 0);
        assert_eq!(
            view.summary,
            DetailSummary::Keys(KeysSummary {
                keys: KeyList::Known(vec!["username".to_string()])
            })
        );
        assert_eq!(
            view.tabs,
            [DetailTab::Overview, DetailTab::Events, DetailTab::Yaml]
        );
        let unknown = SecretMeta {
            meta: Meta {
                name: Sym::new("tls"),
                namespace: Some(Sym::new("payments")),
                ..Meta::default()
            },
            keys: KeyNames::Unknown,
        };
        let key = state.upsert_secret(unknown);
        let DetailSummary::Keys(summary) = detail_view(&state, &key, 0).summary else {
            panic!("a key summary");
        };
        assert_eq!(summary.keys, KeyList::Unknown);
    }

    fn named(namespace: Option<&str>, name: &str) -> Meta {
        Meta {
            name: Sym::new(name),
            namespace: namespace.map(Sym::new),
            ..Meta::default()
        }
    }

    /// An entry with its own store counts as much as `spec.secretStoreRef`.
    #[test]
    fn a_store_names_the_external_secrets_that_read_from_it() {
        let store = |kind: StoreKind| StoreRef {
            kind,
            name: Sym::new("vault"),
        };
        let own = |kind: StoreKind| DataEntry {
            source_ref: Some(SourceRef {
                store_ref: Some(store(kind)),
                generator_ref: None,
            }),
            ..DataEntry::default()
        };
        let mut state = State::new();
        let mut add = |namespace: &str, name: &str, main: Option<StoreKind>, data| {
            state.upsert_external_secret(ExternalSecret {
                meta: named(Some(namespace), name),
                store_ref: main.map(store).unwrap_or_default(),
                data,
                ..ExternalSecret::default()
            })
        };
        let db = add("payments", "db", Some(StoreKind::SecretStore), Vec::new());
        let entry = add("payments", "entry", None, vec![own(StoreKind::SecretStore)]);
        let elsewhere = add("shop", "db", Some(StoreKind::SecretStore), Vec::new());
        let whole = add(
            "shop",
            "whole",
            Some(StoreKind::ClusterSecretStore),
            vec![own(StoreKind::ClusterSecretStore)],
        );
        let mut readers = |namespace: Option<&str>, scope: StoreScope| {
            let key = state.upsert_secret_store(SecretStore {
                meta: named(namespace, "vault"),
                scope,
                ..SecretStore::default()
            });
            let DetailSummary::Store(summary) = detail_view(&state, &key, 0).summary else {
                panic!("a store summary");
            };
            assert_eq!(summary.reader_count as usize, summary.readers.len());
            summary.readers
        };
        assert_eq!(
            readers(Some("payments"), StoreScope::Namespaced),
            [db, entry]
        );
        assert_eq!(readers(Some("shop"), StoreScope::Namespaced), [elsewhere]);
        assert_eq!(readers(None, StoreScope::Cluster), [whole]);
    }

    #[test]
    fn a_missing_object_is_not_found() {
        let state = State::new();
        let key = ObjectKey::namespaced(Kind::ExternalSecret, "payments", "gone");
        let view = detail_view(&state, &key, 0);
        assert_eq!(view.presence, DetailPresence::NotFound);
        assert_eq!(view.summary, DetailSummary::Empty);
        assert_eq!(view.header.status, DetailStatus::None);
        assert_eq!(view.header.freshness, Freshness::Untracked);
    }
}
