//! The watches of a connected session.
//!
//! | Kind | Watch |
//! |---|---|
//! | Pods, ExternalSecrets, SecretStores | cluster-wide; per namespace when refused |
//! | ClusterSecretStores | cluster-wide |
//! | Events | `involvedObject.kind=ExternalSecret`, then `type=Warning` once the first one listed |
//! | Secrets, ConfigMaps (metadata only) | per namespace holding ExternalSecrets, or of the selected Pod |
//!
//! Every watch event becomes an engine delta in arrival order. The set of running
//! watches is computed again ([`WatchSet::reconcile`]) whenever the namespaces of
//! interest change, a cluster-wide watch is refused or the Event list completes; a
//! watch that is no longer wanted is aborted (its connection closes), and the engine
//! forgets the scope of a per-namespace one ([`EngineInput::Unwatched`]).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crossbeam_channel::Sender;
use futures_util::StreamExt;
use kd_api::connection::{AccessLimit, AccessLimitReason};
use kd_api::{Code, Kind};
use kd_core::identity::{ConfirmedIdentity, Refusal, plan_namespaces};
use kd_core::live::{ApiTransport, HasCode, ResourceSpec, WatchEvent};
use kd_core::watch::{ListPriority, ListScheduler, StreamingList, WatchConfig, watch};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use super::{ConnectionUpdate, EngineInput};
use crate::clock::system_now;
use crate::live::LiveTuning;

/// The field selector of the first Event watch.
const ESO_EVENTS: &str = "involvedObject.kind=ExternalSecret";

/// The field selector of the second Event watch, and of per-namespace Event watches.
const WARNING_EVENTS: &str = "type=Warning";

/// The ESO API group, as discovery serves it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum EsoApi {
    /// Served at this version (`v1` or `v1beta1`).
    Served {
        /// The version watched.
        version: String,
    },
    /// The group is not served: "ESO n'est pas installé".
    Absent,
    /// Served, but in no version the app reads.
    Unsupported {
        /// The preferred version of the server.
        version: String,
    },
    /// Discovery failed: `v1` is tried.
    Unknown,
}

impl EsoApi {
    /// The version to watch, if any.
    fn version(&self) -> Option<&str> {
        match self {
            EsoApi::Served { version } => Some(version),
            EsoApi::Unknown => Some("v1"),
            EsoApi::Absent | EsoApi::Unsupported { .. } => None,
        }
    }
}

/// Reads `/apis/external-secrets.io` and picks the version to watch: `v1`, else
/// `v1beta1` (the CRD storage version is not read in v0.1).
pub(crate) async fn discover_eso(transport: &dyn ApiTransport) -> EsoApi {
    let request = http::Request::get("/apis/external-secrets.io")
        .header(http::header::ACCEPT, "application/json")
        .body(Vec::new());
    let Ok(request) = request else {
        return EsoApi::Unknown;
    };
    let response = match transport.send(request).await {
        Ok(response) => response,
        Err(error) => {
            tracing::info!(code = %error.code(), "ESO discovery failed");
            return EsoApi::Unknown;
        }
    };
    match response.status().as_u16() {
        200 => {}
        404 => return EsoApi::Absent,
        status => {
            tracing::info!(status, "ESO discovery refused");
            return EsoApi::Unknown;
        }
    }
    let Ok(body) = response.into_body().collect_limited(64 * 1024).await else {
        return EsoApi::Unknown;
    };
    parse_group(&body)
}

/// The version choice from an `APIGroup` body.
fn parse_group(body: &[u8]) -> EsoApi {
    #[derive(serde::Deserialize)]
    struct Version {
        version: String,
    }
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Group {
        #[serde(default)]
        versions: Vec<Version>,
        preferred_version: Option<Version>,
    }
    let Ok(group) = serde_json::from_slice::<Group>(body) else {
        return EsoApi::Unknown;
    };
    for wanted in ["v1", "v1beta1"] {
        if group.versions.iter().any(|served| served.version == wanted) {
            return EsoApi::Served {
                version: wanted.to_string(),
            };
        }
    }
    let version = group
        .preferred_version
        .map(|preferred| preferred.version)
        .or_else(|| {
            group
                .versions
                .into_iter()
                .next()
                .map(|served| served.version)
        })
        .unwrap_or_default();
    EsoApi::Unsupported {
        version: kd_api::text::display_safe(&version)
            .chars()
            .take(32)
            .collect(),
    }
}

/// Which watch of a kind and namespace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Variant {
    /// The watch of the kind (Events: the ESO Events).
    Main,
    /// The second Event watch, `type=Warning`, without list semantics.
    Warnings,
}

/// One watch.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct WatchKey {
    kind: Kind,
    namespace: Option<String>,
    variant: Variant,
}

/// What a watch task tells the set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WatchNote {
    /// The cluster-wide watch of a namespaced kind was refused (403): watch it
    /// namespace by namespace.
    ClusterForbidden(Kind),
    /// A cluster-scoped kind cannot be read at all.
    Unreadable(Kind),
    /// A per-namespace watch was refused (403) too.
    NamespaceForbidden {
        /// The kind.
        kind: Kind,
        /// The namespace.
        namespace: String,
    },
    /// A per-namespace watch listed: the namespace is readable.
    NamespaceListed {
        /// The kind.
        kind: Kind,
        /// The namespace.
        namespace: String,
    },
    /// The initial list of the ESO Event watch completed.
    EventsListed,
}

/// What a [`WatchSet`] is built from.
pub(crate) struct WatchSetParts {
    pub(crate) transport: Arc<dyn ApiTransport>,
    pub(crate) inputs: Sender<EngineInput>,
    pub(crate) seq: Arc<AtomicU64>,
    pub(crate) tuning: LiveTuning,
    pub(crate) eso: EsoApi,
    pub(crate) context: String,
    pub(crate) context_namespace: Option<String>,
    pub(crate) fallback_namespaces: Vec<String>,
    pub(crate) namespace_cap: usize,
    pub(crate) identity: Option<ConfirmedIdentity>,
}

/// The running watches of a session. Dropping it aborts them.
pub(crate) struct WatchSet {
    transport: Arc<dyn ApiTransport>,
    scheduler: Arc<ListScheduler>,
    inputs: Sender<EngineInput>,
    seq: Arc<AtomicU64>,
    tuning: LiveTuning,
    eso: EsoApi,
    context: String,
    context_namespace: Option<String>,
    fallback_namespaces: Vec<String>,
    namespace_cap: usize,
    identity: Option<ConfirmedIdentity>,
    notes: mpsc::UnboundedSender<WatchNote>,
    note_receiver: mpsc::UnboundedReceiver<WatchNote>,
    running: BTreeMap<WatchKey, JoinHandle<()>>,
    /// Namespaced kinds whose cluster-wide watch was refused.
    refused: BTreeSet<Kind>,
    /// Kinds already reported unreadable.
    unreadable: BTreeSet<Kind>,
    /// The fallback namespaces whose watch of a refused kind was refused too: a kind
    /// refused in every namespace watched is "non lisible", not a "Vue limitée".
    forbidden_in: BTreeMap<Kind, BTreeSet<String>>,
    /// The ESO Event watch listed at least once: the Warning watch may run.
    events_listed: bool,
    interest: BTreeSet<String>,
    /// The last limit sent for each kind and sort of limit (rights or cap), so that
    /// each change is sent once.
    limits_sent: BTreeMap<(Kind, LimitSort), String>,
}

/// The sort of a limit: a kind has at most one rights limit (read in fewer
/// namespaces, or not at all) and one namespace cap limit at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum LimitSort {
    /// `Rights` or `Unreadable`.
    Rights,
    /// `NamespaceCap`.
    Cap,
}

impl WatchSet {
    /// A set with no watch running yet.
    pub(crate) fn new(parts: WatchSetParts) -> Self {
        let (notes, note_receiver) = mpsc::unbounded_channel();
        WatchSet {
            scheduler: Arc::new(ListScheduler::new(parts.tuning.max_concurrent_lists)),
            transport: parts.transport,
            inputs: parts.inputs,
            seq: parts.seq,
            tuning: parts.tuning,
            eso: parts.eso,
            context: parts.context,
            context_namespace: parts.context_namespace,
            fallback_namespaces: parts.fallback_namespaces,
            namespace_cap: parts.namespace_cap.max(1),
            identity: parts.identity,
            notes,
            note_receiver,
            running: BTreeMap::new(),
            refused: BTreeSet::new(),
            unreadable: BTreeSet::new(),
            forbidden_in: BTreeMap::new(),
            events_listed: false,
            interest: BTreeSet::new(),
            limits_sent: BTreeMap::new(),
        }
    }

    /// The LIST scheduler of the session (the overview readings share its cap).
    pub(crate) fn scheduler(&self) -> Arc<ListScheduler> {
        Arc::clone(&self.scheduler)
    }

    /// Sets the namespaces of interest and adjusts the watches.
    pub(crate) fn set_interest(&mut self, interest: BTreeSet<String>) {
        self.interest = interest;
        self.reconcile();
    }

    /// Restarts every watch (wake-up, clock jump): each one lists again.
    pub(crate) fn restart_all(&mut self) {
        for (_, task) in std::mem::take(&mut self.running) {
            task.abort();
        }
        self.events_listed = false;
        self.reconcile();
    }

    /// The next note of a watch task (never ends: the set keeps a sender).
    pub(crate) async fn next_note(&mut self) -> WatchNote {
        match self.note_receiver.recv().await {
            Some(note) => note,
            None => std::future::pending().await,
        }
    }

    /// Handles a note of a watch task.
    pub(crate) fn handle_note(&mut self, note: WatchNote) {
        match note {
            WatchNote::ClusterForbidden(kind) => {
                tracing::info!(
                    kind = kind.as_str(),
                    "cluster-wide watch refused: per namespace"
                );
                self.refused.insert(kind);
                self.reconcile();
            }
            WatchNote::Unreadable(kind) => {
                if self.unreadable.insert(kind) {
                    let refusal = self.refusal(kind, None);
                    let limit = AccessLimit {
                        kind,
                        reason: AccessLimitReason::Unreadable {
                            code: refusal.code(),
                            params: refusal.params(),
                            can_i: refusal.can_i().command_line(Some(&self.context)),
                        },
                    };
                    self.send_limit(limit);
                }
            }
            WatchNote::NamespaceForbidden { kind, namespace } => {
                if !self.refused.contains(&kind) {
                    // A watch that is per namespace by design (Secrets, ConfigMaps):
                    // its scope shows the refusal.
                    return;
                }
                let forbidden = self.forbidden_in.entry(kind).or_default();
                if forbidden.insert(namespace) {
                    self.check_fallback_readable(kind);
                }
            }
            WatchNote::NamespaceListed { kind, namespace } => {
                let removed = self
                    .forbidden_in
                    .get_mut(&kind)
                    .is_some_and(|forbidden| forbidden.remove(&namespace));
                if removed {
                    // The "Vue limitée" limit comes back with the next plan.
                    self.reconcile();
                }
            }
            WatchNote::EventsListed => {
                // A relist of the ESO Events replaced the whole Event scope: the
                // Warning watch lists again after it.
                let warnings = WatchKey {
                    kind: Kind::Event,
                    namespace: None,
                    variant: Variant::Warnings,
                };
                if let Some(task) = self.running.remove(&warnings) {
                    task.abort();
                }
                self.events_listed = true;
                self.reconcile();
            }
        }
    }

    /// Sends the "non lisible" limit of a refused kind when every namespace of its
    /// fallback plan refused it too, instead of a "Vue limitée à N
    /// namespaces" that would claim it is read there.
    fn check_fallback_readable(&mut self, kind: Kind) {
        let tracked = self.fallback_plan();
        let Some(forbidden) = self.forbidden_in.get(&kind) else {
            return;
        };
        if tracked.is_empty()
            || !tracked
                .iter()
                .all(|namespace| forbidden.contains(namespace))
        {
            return;
        }
        // One namespace: the command checks that namespace; several: cluster-wide.
        let namespace = match tracked.as_slice() {
            [only] => Some(only.as_str()),
            _ => None,
        };
        let refusal = self.refusal(kind, namespace);
        self.send_limit(AccessLimit {
            kind,
            reason: AccessLimitReason::Unreadable {
                code: refusal.code(),
                params: refusal.params(),
                can_i: refusal.can_i().command_line(Some(&self.context)),
            },
        });
    }

    /// Starts the wanted watches that do not run, and aborts the others. The engine is
    /// told of an aborted per-namespace watch (its namespace left the plan), so that its
    /// scope is no longer shown as current or counted (`Engine::unwatch`; the scope of a
    /// cluster-wide watch stays, with its refusal).
    fn reconcile(&mut self) {
        let wanted = self.wanted();
        let stale: Vec<WatchKey> = self
            .running
            .keys()
            .filter(|key| !wanted.contains(key))
            .cloned()
            .collect();
        for key in stale {
            if let Some(task) = self.running.remove(&key) {
                task.abort();
            }
            if key.variant == Variant::Main
                && let Some(namespace) = key.namespace
            {
                let scope = kd_api::Scope {
                    kind: key.kind,
                    namespace: Some(namespace),
                };
                let _ = self.inputs.send(EngineInput::Unwatched(scope));
            }
        }
        for key in wanted {
            let finished = self.running.get(&key).is_some_and(JoinHandle::is_finished);
            if finished {
                self.running.remove(&key);
            }
            if !self.running.contains_key(&key) {
                let task = self.spawn(&key);
                self.running.insert(key, task);
            }
        }
    }

    /// The watches the session needs now.
    fn wanted(&mut self) -> BTreeSet<WatchKey> {
        let mut wanted = BTreeSet::new();
        let mut kinds = vec![Kind::Pod];
        if self.eso.version().is_some() {
            kinds.extend([Kind::ExternalSecret, Kind::SecretStore]);
            wanted.insert(main(Kind::ClusterSecretStore, None));
        }
        kinds.push(Kind::Event);
        let fallback = self.fallback_plan();
        for kind in kinds {
            if self.refused.contains(&kind) {
                for namespace in &fallback {
                    wanted.insert(main(kind, Some(namespace.clone())));
                }
            } else {
                wanted.insert(main(kind, None));
            }
        }
        if !self.refused.contains(&Kind::Event) && self.events_listed {
            wanted.insert(WatchKey {
                kind: Kind::Event,
                namespace: None,
                variant: Variant::Warnings,
            });
        }
        for namespace in self.secret_namespaces() {
            wanted.insert(main(Kind::Secret, Some(namespace.clone())));
            wanted.insert(main(Kind::ConfigMap, Some(namespace)));
        }
        wanted
    }

    /// The namespaces of the per-namespace fallback: the context
    /// namespace, the configured list, then the namespaces of interest, within the cap.
    fn fallback_plan(&mut self) -> Vec<String> {
        if self.refused.is_empty() {
            return Vec::new();
        }
        let discovered: Vec<String> = self.interest.iter().cloned().collect();
        let plan = plan_namespaces(
            self.context_namespace.as_deref(),
            &self.fallback_namespaces,
            &discovered,
            self.namespace_cap,
        );
        let tracked = plan.tracked().to_vec();
        for kind in self.refused.clone() {
            let every_namespace_refused = self.forbidden_in.get(&kind).is_some_and(|forbidden| {
                !tracked.is_empty()
                    && tracked
                        .iter()
                        .all(|namespace| forbidden.contains(namespace))
            });
            if every_namespace_refused {
                // Its "non lisible" limit stands (see `check_fallback_readable`).
                continue;
            }
            let refusal = self.refusal(kind, None);
            self.send_limit(AccessLimit {
                kind,
                reason: AccessLimitReason::Rights {
                    namespaces: tracked.clone(),
                    code: refusal.code(),
                    params: refusal.params(),
                    can_i: refusal.can_i().command_line(Some(&self.context)),
                },
            });
            if let Some(cap) = plan.cap_notice() {
                self.send_cap(kind, cap.tracked, cap.total, plan.untracked().to_vec());
            }
        }
        tracked
    }

    /// The namespaces whose Secrets and ConfigMaps are watched: the namespaces of
    /// interest, within the cap (never cluster-wide).
    fn secret_namespaces(&mut self) -> Vec<String> {
        let mut namespaces: Vec<String> = self.context_namespace.iter().cloned().collect();
        for namespace in &self.interest {
            if !namespaces.contains(namespace) {
                namespaces.push(namespace.clone());
            }
        }
        if namespaces.len() > self.namespace_cap {
            let untracked = namespaces.split_off(self.namespace_cap);
            let total = namespaces.len() + untracked.len();
            self.send_cap(Kind::Secret, namespaces.len(), total, untracked);
        }
        namespaces
    }

    /// The refusal of `kind` in `namespace`, for the messages.
    fn refusal(&self, kind: Kind, namespace: Option<&str>) -> Refusal {
        Refusal::list_watch(&self.spec(kind), namespace, self.identity.as_ref())
    }

    /// Sends a namespace cap limit once per value.
    fn send_cap(&mut self, kind: Kind, tracked: usize, total: usize, untracked: Vec<String>) {
        self.send_limit(AccessLimit {
            kind,
            reason: AccessLimitReason::NamespaceCap {
                tracked: u32::try_from(tracked).unwrap_or(u32::MAX),
                total: u32::try_from(total).unwrap_or(u32::MAX),
                untracked,
            },
        });
    }

    /// Sends `limit` unless it is the last one sent for its kind and sort.
    fn send_limit(&mut self, limit: AccessLimit) {
        let sort = match limit.reason {
            AccessLimitReason::Rights { .. } | AccessLimitReason::Unreadable { .. } => {
                LimitSort::Rights
            }
            AccessLimitReason::NamespaceCap { .. } => LimitSort::Cap,
        };
        let fingerprint = format!("{limit:?}");
        let slot = (limit.kind, sort);
        if self.limits_sent.get(&slot) != Some(&fingerprint) {
            self.limits_sent.insert(slot, fingerprint);
            let update = EngineInput::Connection(ConnectionUpdate::Limit(limit));
            let _ = self.inputs.send(update);
        }
    }

    /// The resource of `kind`.
    fn spec(&self, kind: Kind) -> ResourceSpec {
        let version = self.eso.version().unwrap_or("v1");
        match kind {
            Kind::ExternalSecret => ResourceSpec::external_secrets(version),
            Kind::SecretStore => ResourceSpec::secret_stores(version),
            Kind::ClusterSecretStore => ResourceSpec::cluster_secret_stores(version),
            Kind::Secret => ResourceSpec::secrets_metadata(),
            Kind::ConfigMap => ResourceSpec::config_maps_metadata(),
            Kind::Event => ResourceSpec::events(),
            Kind::Pod | Kind::Owner | Kind::Resource(_) => ResourceSpec::pods(),
        }
    }

    /// Starts the task of one watch.
    fn spawn(&self, key: &WatchKey) -> JoinHandle<()> {
        let spec = self.spec(key.kind);
        let field_selector = match (key.kind, key.variant, &key.namespace) {
            (Kind::Event, Variant::Main, None) => Some(ESO_EVENTS.to_string()),
            (Kind::Event, _, _) => Some(WARNING_EVENTS.to_string()),
            _ => None,
        };
        let priority = match key.kind {
            Kind::Pod | Kind::ExternalSecret => ListPriority::Visible,
            _ => ListPriority::Background,
        };
        let config = WatchConfig {
            field_selector,
            timeout_seconds: self.tuning.watch_timeout_seconds,
            deadline_margin: self.tuning.deadline_margin,
            page_size: self.tuning.page_size,
            streaming_list: if self.tuning.streaming_lists {
                StreamingList::Auto
            } else {
                StreamingList::Never
            },
            priority,
            ..WatchConfig::default()
        };
        let stream = watch(
            Arc::clone(&self.transport),
            Arc::clone(&self.scheduler),
            spec.clone(),
            key.namespace.clone(),
            config,
        );
        let task = WatchTask {
            kind: key.kind,
            namespace: key.namespace.clone(),
            variant: key.variant,
            namespaced: spec.namespaced,
            inputs: self.inputs.clone(),
            seq: Arc::clone(&self.seq),
            notes: self.notes.clone(),
        };
        tracing::debug!(
            kind = key.kind.as_str(),
            namespace = key.namespace.as_deref().unwrap_or("*"),
            "watch started"
        );
        tokio::spawn(task.run(stream))
    }
}

impl Drop for WatchSet {
    fn drop(&mut self) {
        for (_, task) in std::mem::take(&mut self.running) {
            task.abort();
        }
    }
}

/// The main watch of `kind` in `namespace`.
fn main(kind: Kind, namespace: Option<String>) -> WatchKey {
    WatchKey {
        kind,
        namespace,
        variant: Variant::Main,
    }
}

/// The task of one watch: turns its events into engine deltas.
struct WatchTask {
    kind: Kind,
    namespace: Option<String>,
    variant: Variant,
    namespaced: bool,
    inputs: Sender<EngineInput>,
    seq: Arc<AtomicU64>,
    notes: mpsc::UnboundedSender<WatchNote>,
}

impl WatchTask {
    async fn run(self, mut stream: kd_core::watch::WatchStream) {
        while let Some(event) = stream.next().await {
            let event = match (self.variant, event) {
                // The Warning watch adds and updates Events; the list semantics (which
                // replace the whole Event scope) belong to the ESO Event watch.
                (Variant::Warnings, WatchEvent::InitStarted | WatchEvent::InitDone) => continue,
                (Variant::Warnings, WatchEvent::InitApplied(object)) => WatchEvent::Added(object),
                (_, event) => event,
            };
            let note = self.note_of(&event);
            let refused_cluster_wide = note == Some(WatchNote::ClusterForbidden(self.kind));
            let seq = self.seq.fetch_add(1, Ordering::SeqCst) + 1;
            let delta = event.into_delta(seq, system_now(), self.kind, self.namespace.clone());
            if self.inputs.send(EngineInput::Delta(delta)).is_err() {
                return;
            }
            if let Some(note) = note {
                let _ = self.notes.send(note);
            }
            if refused_cluster_wide {
                // The set starts the per-namespace watches instead.
                return;
            }
        }
    }

    /// The note an event gives, if any.
    fn note_of(&self, event: &WatchEvent) -> Option<WatchNote> {
        match event {
            WatchEvent::InitDone
                if self.kind == Kind::Event
                    && self.variant == Variant::Main
                    && self.namespace.is_none() =>
            {
                Some(WatchNote::EventsListed)
            }
            WatchEvent::Error(failure) if failure.code == Code::RbacForbidden => {
                match (&self.namespace, self.namespaced) {
                    (None, true) => Some(WatchNote::ClusterForbidden(self.kind)),
                    (None, false) => Some(WatchNote::Unreadable(self.kind)),
                    (Some(namespace), _) if self.variant == Variant::Main => {
                        Some(WatchNote::NamespaceForbidden {
                            kind: self.kind,
                            namespace: namespace.clone(),
                        })
                    }
                    (Some(_), _) => None,
                }
            }
            WatchEvent::InitDone if self.variant == Variant::Main => {
                self.namespace
                    .as_ref()
                    .map(|namespace| WatchNote::NamespaceListed {
                        kind: self.kind,
                        namespace: namespace.clone(),
                    })
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_prefers_v1_then_v1beta1() {
        let both = br#"{"kind":"APIGroup","versions":[{"groupVersion":"external-secrets.io/v1","version":"v1"},{"version":"v1beta1"}],"preferredVersion":{"version":"v1"}}"#;
        assert_eq!(
            parse_group(both),
            EsoApi::Served {
                version: "v1".to_string()
            }
        );
        let old = br#"{"versions":[{"version":"v1beta1"},{"version":"v1alpha1"}]}"#;
        assert_eq!(
            parse_group(old),
            EsoApi::Served {
                version: "v1beta1".to_string()
            }
        );
        let future = br#"{"versions":[{"version":"v2"}],"preferredVersion":{"version":"v2"}}"#;
        assert_eq!(
            parse_group(future),
            EsoApi::Unsupported {
                version: "v2".to_string()
            }
        );
        assert_eq!(parse_group(b"not json"), EsoApi::Unknown);
    }
}
