//! Second decoding step: wire structs into the compact [`Pod`], interning every string
//! (the requests and limits of the containers become numbers, their texts are dropped).
//!
//! The only failures left at this step are timestamps that are not RFC 3339 and invalid
//! UIDs; each one reports the JSON path of the field, in the same form as
//! `serde_path_to_error` (`status.containerStatuses[0].lastState.terminated.finishedAt`).

use kd_api::detail::true_is_bad;
use kd_api::{Code, UnixMillis};

use super::wire::{
    WireCondition, WireContainer, WireContainerPort, WireContainerState, WireContainerStatus,
    WireEnvFromSource, WireEnvVar, WireKeySelector, WireKeyToPath, WireLastTerminated,
    WireNamedSource, WirePod, WirePodSpec, WireQuantities, WireResources, WireVolume,
};
use crate::model::condition::{Condition, ConditionStatus};
use crate::model::interner::{Interner, Sym};
use crate::model::pod::{
    ContainerPort, ContainerResources, ContainerSpec, ContainerState, ContainerStatus, EnvFromRef,
    EnvKeyRef, LastTerminated, Pod, PodPhase, PodRequests, RefKind, VolumeRef,
};
use crate::model::quantity::{cpu_milli, memory_mib};
use crate::model::text::RawMessage;
use crate::model::time::parse_rfc3339_millis;
use crate::model::undecoded::DecodeError;

/// JSON path of `status.containerStatuses`.
const CONTAINER_STATUSES_PATH: &str = "status.containerStatuses";
/// JSON path of `status.initContainerStatuses`.
const INIT_CONTAINER_STATUSES_PATH: &str = "status.initContainerStatuses";
/// JSON path of `status.ephemeralContainerStatuses`.
const EPHEMERAL_CONTAINER_STATUSES_PATH: &str = "status.ephemeralContainerStatuses";

/// Converts a decoded wire Pod into the compact [`Pod`].
pub fn pod_from_wire(wire: WirePod, interner: &mut Interner) -> Result<Pod, DecodeError> {
    let meta = wire.metadata.into_meta(interner)?;
    let spec = wire.spec;
    let status = wire.status;
    let requests = pod_requests(&spec);
    let resizes = status.conditions.iter().any(is_resize);

    let mut containers = Vec::with_capacity(spec.containers.len());
    for container in spec.containers {
        containers.push(container_spec(container, interner));
    }
    let mut init_containers = Vec::with_capacity(spec.init_containers.len());
    for container in spec.init_containers {
        init_containers.push(init_container_spec(container, interner));
    }
    if resizes {
        keep_applied_limits(&mut containers, &status.container_statuses);
        keep_applied_limits(&mut init_containers, &status.init_container_statuses);
    }
    let mut ephemeral_containers = Vec::with_capacity(spec.ephemeral_containers.len());
    for container in spec.ephemeral_containers {
        ephemeral_containers.push(container_spec(container, interner));
    }
    let mut image_pull_secrets = Vec::with_capacity(spec.image_pull_secrets.len());
    for secret in spec.image_pull_secrets {
        image_pull_secrets.push(interner.intern(&secret.name));
    }
    let pvc_claims = spec
        .volumes
        .iter()
        .filter_map(|volume| volume.persistent_volume_claim.as_ref())
        .filter(|claim| !claim.claim_name.is_empty())
        .map(|claim| interner.intern(&claim.claim_name))
        .collect();
    let service_account = intern_non_empty(spec.service_account_name.as_deref(), interner);

    Ok(Pod {
        meta,
        node_name: intern_non_empty(spec.node_name.as_deref(), interner),
        containers,
        init_containers,
        ephemeral_containers,
        volumes: volume_refs(spec.volumes, interner),
        image_pull_secrets,
        service_account,
        pvc_claims,
        phase: pod_phase(status.phase.as_deref(), interner),
        reason: intern_non_empty(status.reason.as_deref(), interner),
        message: sanitized_message(status.message.as_deref()),
        conditions: conditions(status.conditions, interner)?,
        container_statuses: container_statuses(
            status.container_statuses,
            CONTAINER_STATUSES_PATH,
            interner,
        )?,
        init_container_statuses: container_statuses(
            status.init_container_statuses,
            INIT_CONTAINER_STATUSES_PATH,
            interner,
        )?,
        ephemeral_container_statuses: container_statuses(
            status.ephemeral_container_statuses,
            EPHEMERAL_CONTAINER_STATUSES_PATH,
            interner,
        )?,
        requests,
    })
}

/// What the Pod asks for, as the scheduler adds it: the larger of the containers with
/// every sidecar, and of each init container with the sidecars started before it; then
/// the overhead of its RuntimeClass. `None` when it asks for nothing.
fn pod_requests(spec: &WirePodSpec) -> Option<PodRequests> {
    let add = |first: PodRequests, second: PodRequests| PodRequests {
        cpu_milli: first.cpu_milli.saturating_add(second.cpu_milli),
        memory_mib: first.memory_mib.saturating_add(second.memory_mib),
    };
    let mut running = spec
        .containers
        .iter()
        .map(|container| requests_of(&container.resources.requests))
        .fold(PodRequests::default(), add);
    let mut sidecars = PodRequests::default();
    let mut starting = PodRequests::default();
    for container in &spec.init_containers {
        let own = requests_of(&container.resources.requests);
        let with_sidecars = add(sidecars, own);
        if container.restart_policy.as_deref() == Some("Always") {
            sidecars = with_sidecars;
            running = add(running, own);
        }
        starting.cpu_milli = starting.cpu_milli.max(with_sidecars.cpu_milli);
        starting.memory_mib = starting.memory_mib.max(with_sidecars.memory_mib);
    }
    let larger = PodRequests {
        cpu_milli: running.cpu_milli.max(starting.cpu_milli),
        memory_mib: running.memory_mib.max(starting.memory_mib),
    };
    let total = add(larger, requests_of(&spec.overhead));
    (total != PodRequests::default()).then_some(total)
}

/// Two quantities as numbers; one that is absent or not understood asks for nothing.
fn requests_of(wire: &WireQuantities) -> PodRequests {
    PodRequests {
        cpu_milli: wire.cpu.as_deref().and_then(cpu_milli).unwrap_or(0),
        memory_mib: wire.memory.as_deref().and_then(memory_mib).unwrap_or(0),
    }
}

/// Interns a string, `None` when it is absent or empty (the API server never sends an
/// empty reason, phase or node name on purpose).
fn intern_non_empty(text: Option<&str>, interner: &mut Interner) -> Option<Sym> {
    text.filter(|text| !text.is_empty())
        .map(|text| interner.intern(text))
}

/// Sanitizes a raw cluster message, `None` when it is absent or empty.
fn sanitized_message(text: Option<&str>) -> Option<RawMessage> {
    text.filter(|text| !text.is_empty())
        .map(RawMessage::sanitized)
}

/// Parses an optional RFC 3339 timestamp. `json_path` builds the path of the field and
/// is only called on failure, so a valid timestamp costs no allocation.
fn optional_time(
    text: Option<&str>,
    json_path: impl FnOnce() -> String,
) -> Result<Option<UnixMillis>, DecodeError> {
    let Some(text) = text else {
        return Ok(None);
    };
    match parse_rfc3339_millis(text) {
        Ok(millis) => Ok(Some(millis)),
        Err(_) => Err(DecodeError::new(Code::DecodeInvalidTimestamp, &json_path())),
    }
}

/// `status.phase`, unknown values kept in [`PodPhase::Other`].
fn pod_phase(text: Option<&str>, interner: &mut Interner) -> Option<PodPhase> {
    let text = text.filter(|text| !text.is_empty())?;
    let phase = match text {
        "Pending" => PodPhase::Pending,
        "Running" => PodPhase::Running,
        "Succeeded" => PodPhase::Succeeded,
        "Failed" => PodPhase::Failed,
        "Unknown" => PodPhase::Unknown,
        other => PodPhase::Other(interner.intern(other)),
    };
    Some(phase)
}

// ---- containers ----

/// A regular or ephemeral container: `restartPolicy` is not kept.
fn container_spec(wire: WireContainer, interner: &mut Interner) -> ContainerSpec {
    ContainerSpec {
        name: interner.intern(&wire.name),
        restart_policy: None,
        env_key_refs: env_key_refs(wire.env, interner),
        env_from: env_from_refs(wire.env_from, interner),
        image: intern_non_empty(wire.image.as_deref(), interner),
        ports: container_ports(wire.ports, interner),
        resources: container_resources(&wire.resources),
    }
}

/// `resources` as numbers; one that is absent, not understood or 0 is not kept.
fn container_resources(wire: &WireResources) -> ContainerResources {
    let cpu = |quantities: &WireQuantities| {
        quantities
            .cpu
            .as_deref()
            .and_then(cpu_milli)
            .filter(|milli| *milli > 0)
    };
    let memory = |quantities: &WireQuantities| {
        quantities
            .memory
            .as_deref()
            .and_then(memory_mib)
            .filter(|mib| *mib > 0)
    };
    ContainerResources {
        cpu_request: cpu(&wire.requests),
        cpu_limit: cpu(&wire.limits),
        memory_request: memory(&wire.requests),
        memory_limit: memory(&wire.limits),
    }
}

/// Whether a new size of the Pod waits for its Node, or is being applied.
fn is_resize(condition: &WireCondition) -> bool {
    condition.status == "True"
        && matches!(
            condition.condition_type.as_str(),
            "PodResizePending" | "PodResizeInProgress"
        )
}

/// Gives `containers` the limits they run with, as their `statuses` say, in place of the wanted
/// ones of the spec. The requests stay: the scheduler counts those of the spec already.
fn keep_applied_limits(containers: &mut [ContainerSpec], statuses: &[WireContainerStatus]) {
    for container in containers {
        let applied = statuses
            .iter()
            .find(|status| status.name == container.name.as_str())
            .and_then(|status| status.resources.as_ref());
        if let Some(applied) = applied.map(container_resources) {
            container.resources.cpu_limit = applied.cpu_limit;
            container.resources.memory_limit = applied.memory_limit;
        }
    }
}

/// `ports[]`, in spec order: an entry whose `containerPort` is not 1 to 65535 is left
/// out (the API server never sends one).
fn container_ports(ports: Vec<WireContainerPort>, interner: &mut Interner) -> Vec<ContainerPort> {
    ports
        .into_iter()
        .filter_map(|wire| {
            let port = wire
                .container_port
                .and_then(|port| u16::try_from(port).ok())
                .filter(|port| *port > 0)?;
            Some(ContainerPort {
                name: intern_non_empty(wire.name.as_deref(), interner),
                port,
                protocol: intern_non_empty(wire.protocol.as_deref(), interner),
            })
        })
        .collect()
}

/// An init container: `restartPolicy` is kept (`Always` makes it a sidecar).
fn init_container_spec(wire: WireContainer, interner: &mut Interner) -> ContainerSpec {
    let restart_policy = intern_non_empty(wire.restart_policy.as_deref(), interner);
    let mut spec = container_spec(wire, interner);
    spec.restart_policy = restart_policy;
    spec
}

/// `env[].valueFrom.secretKeyRef` and `configMapKeyRef`, in the order of `env`.
fn env_key_refs(env: Vec<WireEnvVar>, interner: &mut Interner) -> Vec<EnvKeyRef> {
    let mut refs = Vec::new();
    for variable in env {
        let Some(source) = variable.value_from else {
            continue;
        };
        if let Some(selector) = source.secret_key_ref {
            refs.push(env_key_ref(RefKind::Secret, selector, interner));
        }
        if let Some(selector) = source.config_map_key_ref {
            refs.push(env_key_ref(RefKind::ConfigMap, selector, interner));
        }
    }
    refs
}

fn env_key_ref(kind: RefKind, selector: WireKeySelector, interner: &mut Interner) -> EnvKeyRef {
    EnvKeyRef {
        kind,
        name: interner.intern(&selector.name),
        key: interner.intern(&selector.key),
        optional: selector.optional.unwrap_or(false),
    }
}

/// `envFrom[].secretRef` and `configMapRef`, in the order of `envFrom`.
fn env_from_refs(env_from: Vec<WireEnvFromSource>, interner: &mut Interner) -> Vec<EnvFromRef> {
    let mut refs = Vec::new();
    for source in env_from {
        if let Some(reference) = source.secret_ref {
            refs.push(EnvFromRef {
                kind: RefKind::Secret,
                name: interner.intern(&reference.name),
                optional: reference.optional.unwrap_or(false),
            });
        }
        if let Some(reference) = source.config_map_ref {
            refs.push(EnvFromRef {
                kind: RefKind::ConfigMap,
                name: interner.intern(&reference.name),
                optional: reference.optional.unwrap_or(false),
            });
        }
    }
    refs
}

// ---- volumes ----

/// One Secret or ConfigMap referenced by a volume, before interning.
struct VolumeSource {
    kind: RefKind,
    name: String,
    items: Vec<WireKeyToPath>,
    optional: Option<bool>,
    projected: bool,
}

impl VolumeSource {
    fn named(kind: RefKind, source: WireNamedSource, projected: bool) -> Self {
        VolumeSource {
            kind,
            name: source.name,
            items: source.items,
            optional: source.optional,
            projected,
        }
    }
}

/// The Secret and ConfigMap references of `spec.volumes`: one [`VolumeRef`] per `secret`
/// or `configMap` volume, and one per `secret` or `configMap` source of a `projected`
/// volume. Other volume types give nothing.
fn volume_refs(volumes: Vec<WireVolume>, interner: &mut Interner) -> Vec<VolumeRef> {
    let mut refs = Vec::new();
    for volume in volumes {
        let (volume_name, sources) = volume_sources(volume);
        if sources.is_empty() {
            continue;
        }
        let volume_name = interner.intern(&volume_name);
        for source in sources {
            refs.push(VolumeRef {
                volume: volume_name.clone(),
                kind: source.kind,
                name: interner.intern(&source.name),
                items: item_keys(source.items, interner),
                optional: source.optional.unwrap_or(false),
                projected: source.projected,
            });
        }
    }
    refs
}

/// Splits a volume into its name and its Secret or ConfigMap references.
fn volume_sources(volume: WireVolume) -> (String, Vec<VolumeSource>) {
    let mut sources = Vec::new();
    if let Some(secret) = volume.secret {
        // A secret volume names its Secret with `secretName`, not `name`.
        sources.push(VolumeSource {
            kind: RefKind::Secret,
            name: secret.secret_name,
            items: secret.items,
            optional: secret.optional,
            projected: false,
        });
    }
    if let Some(config_map) = volume.config_map {
        sources.push(VolumeSource::named(RefKind::ConfigMap, config_map, false));
    }
    if let Some(projected) = volume.projected {
        for projection in projected.sources {
            if let Some(secret) = projection.secret {
                sources.push(VolumeSource::named(RefKind::Secret, secret, true));
            }
            if let Some(config_map) = projection.config_map {
                sources.push(VolumeSource::named(RefKind::ConfigMap, config_map, true));
            }
        }
    }
    (volume.name, sources)
}

fn item_keys(items: Vec<WireKeyToPath>, interner: &mut Interner) -> Vec<Sym> {
    let mut keys = Vec::with_capacity(items.len());
    for item in items {
        keys.push(interner.intern(&item.key));
    }
    keys
}

// ---- status ----

/// `status.conditions`, every condition kept, without the message of a good `True`
/// ([`true_is_bad`]).
fn conditions(
    wire: Vec<WireCondition>,
    interner: &mut Interner,
) -> Result<Vec<Condition>, DecodeError> {
    let mut conditions = Vec::with_capacity(wire.len());
    for (index, condition) in wire.into_iter().enumerate() {
        let last_transition_at = optional_time(condition.last_transition_time.as_deref(), || {
            format!("status.conditions[{index}].lastTransitionTime")
        })?;
        let status = condition_status(&condition.status, interner);
        let is_good = status == ConditionStatus::True && !true_is_bad(&condition.condition_type);
        let message = if is_good {
            None
        } else {
            sanitized_message(condition.message.as_deref())
        };
        conditions.push(Condition {
            condition_type: interner.intern(&condition.condition_type),
            status,
            reason: intern_non_empty(condition.reason.as_deref(), interner),
            message,
            last_transition_at,
        });
    }
    Ok(conditions)
}

fn condition_status(text: &str, interner: &mut Interner) -> ConditionStatus {
    match text {
        "True" => ConditionStatus::True,
        "False" => ConditionStatus::False,
        "Unknown" => ConditionStatus::Unknown,
        other => ConditionStatus::Other(interner.intern(other)),
    }
}

/// `containerStatuses`, `initContainerStatuses` or `ephemeralContainerStatuses`; `list_path` is
/// the JSON path of the list, used in errors.
fn container_statuses(
    wire: Vec<WireContainerStatus>,
    list_path: &str,
    interner: &mut Interner,
) -> Result<Vec<ContainerStatus>, DecodeError> {
    let mut statuses = Vec::with_capacity(wire.len());
    for (index, status) in wire.into_iter().enumerate() {
        let last_terminated = last_terminated(status.last_state.terminated, interner, || {
            format!("{list_path}[{index}].lastState.terminated.finishedAt")
        })?;
        statuses.push(ContainerStatus {
            name: interner.intern(&status.name),
            ready: status.ready,
            started: status.started,
            restart_count: status.restart_count,
            state: container_state(status.state, interner),
            last_terminated,
        });
    }
    Ok(statuses)
}

/// The current state. When the API server sends more than one state, `waiting` wins over
/// `terminated`, which wins over `running`, the order in which kubectl reads them.
fn container_state(wire: WireContainerState, interner: &mut Interner) -> ContainerState {
    if let Some(waiting) = wire.waiting {
        return ContainerState::Waiting {
            reason: intern_non_empty(waiting.reason.as_deref(), interner),
            message: sanitized_message(waiting.message.as_deref()),
        };
    }
    if let Some(terminated) = wire.terminated {
        return ContainerState::Terminated {
            reason: intern_non_empty(terminated.reason.as_deref(), interner),
            exit_code: terminated.exit_code,
            signal: terminated.signal,
        };
    }
    if wire.running.is_some() {
        return ContainerState::Running;
    }
    ContainerState::Unknown
}

/// `lastState.terminated`, with `finishedAt` in Unix milliseconds.
fn last_terminated(
    wire: Option<WireLastTerminated>,
    interner: &mut Interner,
    finished_at_path: impl FnOnce() -> String,
) -> Result<Option<LastTerminated>, DecodeError> {
    let Some(terminated) = wire else {
        return Ok(None);
    };
    Ok(Some(LastTerminated {
        reason: intern_non_empty(terminated.reason.as_deref(), interner),
        exit_code: terminated.exit_code,
        finished_at: optional_time(terminated.finished_at.as_deref(), finished_at_path)?,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode_pod::wire::{WireTerminated, WireWaiting};
    use serde::de::IgnoredAny;

    #[test]
    fn unknown_phase_is_kept_as_other() {
        let mut interner = Interner::new();
        assert_eq!(
            pod_phase(Some("Running"), &mut interner),
            Some(PodPhase::Running)
        );
        assert_eq!(
            pod_phase(Some("Hibernated"), &mut interner),
            Some(PodPhase::Other(Sym::new("Hibernated")))
        );
        assert_eq!(pod_phase(Some(""), &mut interner), None);
    }

    #[test]
    fn waiting_wins_over_terminated_and_running() {
        let mut interner = Interner::new();
        let wire = WireContainerState {
            waiting: Some(WireWaiting {
                reason: Some("CrashLoopBackOff".to_string()),
                message: None,
            }),
            running: Some(IgnoredAny),
            terminated: Some(WireTerminated {
                reason: Some("Error".to_string()),
                exit_code: 1,
                signal: 0,
            }),
        };
        let state = container_state(wire, &mut interner);
        assert_eq!(
            state,
            ContainerState::Waiting {
                reason: Some(Sym::new("CrashLoopBackOff")),
                message: None,
            }
        );
    }

    #[test]
    fn invalid_timestamp_reports_the_built_path() {
        let error = optional_time(Some("yesterday"), || "a.b[2].c".to_string()).unwrap_err();
        assert_eq!(error.code, Code::DecodeInvalidTimestamp);
        assert_eq!(error.json_path, "a.b[2].c");
        assert_eq!(optional_time(None, || unreachable!()), Ok(None));
    }
}
