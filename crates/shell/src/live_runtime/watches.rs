//! The watches of a connected session.
//!
//! | Kind | Watch |
//! |---|---|
//! | Pods, ExternalSecrets, SecretStores | cluster-wide; per namespace when refused, while the cluster-wide watch is tried again every 30 to 60 s |
//! | ClusterSecretStores | cluster-wide |
//! | Events | `involvedObject.kind=ExternalSecret`, then `type=Warning` once the first one listed; also per namespace when either is refused, while the refused one is tried again every 30 to 60 s |
//! | Secrets, ConfigMaps (metadata only) | per namespace holding ExternalSecrets, or of the selected Pod |
//!
//! Every watch event becomes an engine delta in arrival order. The set of running
//! watches is computed again ([`WatchSet::reconcile`]) whenever the namespaces of
//! interest change, a cluster-wide watch is refused or lists, or the Event list
//! completes; a watch that is no longer wanted is aborted (its connection closes), and
//! the engine forgets the scope of a per-namespace one ([`EngineInput::Unwatched`]).
//!
//! A refused cluster-wide watch keeps running: the watcher tries it again (30 to 60 s,
//! a few fast tries first after a connection loss) while the per-namespace watches of
//! its kind run. Only its first refusal reaches the engine; its later failures are held
//! back until a list starts again, so a refused user sees the same scope, the same
//! limit and the same fallback watches. A wake-up restarts every watch but these and the
//! refused per-namespace watches of a fallback, whose watchers try them again too. Once
//! it lists, the kind leaves its fallback: the per-namespace watches stop and the "Vue
//! limitée" or "non lisible" limit is withdrawn ([`ConnectionUpdate::Unlimited`]). The
//! same list withdraws the "non lisible" limit of ClusterSecretStores. A refused Warning
//! Event watch puts Events in their per-namespace fallback too, and is tried again the
//! same way; while it is refused, the per-namespace Event watches list again after each
//! list of the ESO Event watch. Once it lists, the ESO Event watch lists again once (the
//! refusal made the Event scope "forbidden", and only its list makes that scope live), and
//! that list ends the fallback. A list of the ESO Events replaces those alone: the Warning
//! Events stay until their own list, which follows it, was read ([`EngineInput::Warnings`]).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crossbeam_channel::Sender;
use futures_util::StreamExt;
use kd_api::connection::{AccessLimit, AccessLimitReason};
use kd_api::{Code, Kind};
use kd_core::engine::WarningList;
use kd_core::identity::{ConfirmedIdentity, Refusal, plan_namespaces};
use kd_core::live::{ApiTransport, HasCode, ResourceSpec, WatchEvent};
use kd_core::watch::{ListPriority, ListScheduler, StreamingList, WatchConfig, watch};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use super::discovery::wait_after;
use super::{ConnectionUpdate, EngineInput, Interest};
use crate::clock::system_now;
use crate::live::LiveTuning;

/// The kinds of External Secrets.
const ESO_KINDS: [Kind; 3] = [
    Kind::ExternalSecret,
    Kind::SecretStore,
    Kind::ClusterSecretStore,
];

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
    /// Discovery failed: `v1` is tried until it is known ([`discover_eso_again`]).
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

/// [`discover_eso`] after one that failed, until the cluster says what it serves.
pub(crate) async fn discover_eso_again(transport: &dyn ApiTransport) -> EsoApi {
    let mut failures = 0;
    loop {
        tokio::time::sleep(wait_after(failures)).await;
        failures += 1;
        match discover_eso(transport).await {
            EsoApi::Unknown => {}
            found => return found,
        }
    }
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
    /// The Warning Event watch was refused (403): Events are watched namespace by
    /// namespace too, while it is tried again.
    WarningsForbidden,
    /// The Warning Event watch listed.
    WarningsListed,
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
    /// A cluster-wide watch listed (for Events: the ESO Event watch): a kind refused
    /// before is read cluster-wide again.
    ClusterListed(Kind),
}

/// Where the Warning Event watch stands, for the per-namespace fallback of Events.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Warnings {
    /// Read, or not started yet.
    Read,
    /// Refused: Events are watched per namespace too, while the refused watch is tried
    /// again (30 to 60 s).
    Refused,
    /// Listed again after its refusal, which made the Event scope "forbidden": the ESO
    /// Event watch lists again (once), and its list ends the fallback.
    Relisting,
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
    /// Namespaced kinds whose cluster-wide watch was refused (Events: the ESO Event
    /// watch).
    refused: BTreeSet<Kind>,
    /// The Warning Event watch: its refusal also puts Events in their fallback.
    warnings: Warnings,
    /// Kinds already reported unreadable.
    unreadable: BTreeSet<Kind>,
    /// The fallback namespaces whose watch of a refused kind was refused too: a kind
    /// refused in every namespace watched is "non lisible", not a "Vue limitée".
    forbidden_in: BTreeMap<Kind, BTreeSet<String>>,
    /// The ESO Event watch listed at least once: the Warning watch may run.
    events_listed: bool,
    interest: Interest,
    /// The last limit sent for each kind and sort of limit (rights or cap), so that
    /// each change is sent once.
    limits_sent: BTreeMap<(Kind, LimitSort), String>,
}

/// The sort of a limit: a kind has at most one rights limit (read in fewer
/// namespaces, or not at all) and one namespace cap limit at a time. The newer one of a
/// sort replaces the older.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum LimitSort {
    /// `Rights` or `Unreadable`.
    Rights,
    /// `NamespaceCap`.
    Cap,
}

impl LimitSort {
    /// The sort of `reason`.
    pub(crate) fn of(reason: &AccessLimitReason) -> LimitSort {
        match reason {
            AccessLimitReason::Rights { .. } | AccessLimitReason::Unreadable { .. } => {
                LimitSort::Rights
            }
            AccessLimitReason::NamespaceCap { .. } => LimitSort::Cap,
        }
    }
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
            warnings: Warnings::Read,
            unreadable: BTreeSet::new(),
            forbidden_in: BTreeMap::new(),
            events_listed: false,
            interest: Interest::default(),
            limits_sent: BTreeMap::new(),
        }
    }

    /// The LIST scheduler of the session (the overview readings share its cap).
    pub(crate) fn scheduler(&self) -> Arc<ListScheduler> {
        Arc::clone(&self.scheduler)
    }

    /// Sets the namespaces of interest and adjusts the watches.
    pub(crate) fn set_interest(&mut self, interest: Interest) {
        self.interest = interest;
        self.reconcile();
    }

    /// Takes what the cluster serves of External Secrets, which was not known when the watches
    /// started: those of its kinds go on, start again in the version served, or stop for good.
    pub(crate) fn set_eso(&mut self, eso: EsoApi) {
        let tried = std::mem::replace(&mut self.eso, eso);
        if self.eso.version() == tried.version() {
            return;
        }
        if self.eso.version().is_some() {
            self.running.retain(|key, task| {
                let is_other = !ESO_KINDS.contains(&key.kind);
                if !is_other {
                    task.abort();
                }
                is_other
            });
        } else {
            for kind in ESO_KINDS {
                self.refused.remove(&kind);
                self.unreadable.remove(&kind);
                self.forbidden_in.remove(&kind);
                self.withdraw_limits(kind);
            }
        }
        self.reconcile();
    }

    /// Restarts every watch (wake-up, clock jump): each one lists again. A refused
    /// cluster-wide watch keeps its task: its watcher already tries it again, and a new
    /// one would list, end the fallback of its kind and start it again on its first
    /// refusal (a user who may list but not watch), or report the refusal again. So does
    /// a refused per-namespace watch of a fallback: a new one would list, turn "non
    /// lisible" into "Vue limitée", and send "non lisible" again on its refusal.
    pub(crate) fn restart_all(&mut self) {
        let refused = |key: &WatchKey| match (&key.namespace, key.variant) {
            (None, Variant::Main) => {
                self.refused.contains(&key.kind) || self.unreadable.contains(&key.kind)
            }
            (None, Variant::Warnings) => self.warnings == Warnings::Refused,
            (Some(namespace), _) => self
                .forbidden_in
                .get(&key.kind)
                .is_some_and(|forbidden| forbidden.contains(namespace)),
        };
        self.running.retain(|key, task| {
            let kept = refused(key);
            if !kept {
                task.abort();
            }
            kept
        });
        // The Warning watch starts again after the ESO Event list, unless it is refused
        // (kept above).
        if self.warnings != Warnings::Refused {
            self.events_listed = false;
        }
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
                // A refused kind is already watched per namespace: nothing restarts.
                if self.refused.insert(kind) {
                    tracing::info!(
                        kind = kind.as_str(),
                        "cluster-wide watch refused: per namespace"
                    );
                    self.reconcile();
                }
            }
            WatchNote::WarningsForbidden => {
                // Its task holds back its next refusals: it is tried again at the slow
                // pace, and the ESO Event watch is left alone.
                let first = self.warnings == Warnings::Read;
                self.warnings = Warnings::Refused;
                if first {
                    tracing::info!("Warning Event watch refused: per namespace");
                    self.reconcile();
                }
            }
            WatchNote::WarningsListed => {
                if self.warnings == Warnings::Refused {
                    tracing::info!("Warning Event watch listed: the ESO Event watch lists again");
                    self.warnings = Warnings::Relisting;
                    // The refusal made the Event scope "forbidden": the ESO Event watch,
                    // whose list makes that scope live, lists again (a refused one is
                    // already tried again).
                    if !self.refused.contains(&Kind::Event)
                        && let Some(task) = self.running.remove(&main(Kind::Event, None))
                    {
                        task.abort();
                    }
                    self.reconcile();
                }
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
                if !self.falls_back(kind) {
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
            WatchNote::ClusterListed(kind) => {
                let falling_back = self.falls_back(kind);
                let mut changed = self.refused.remove(&kind);
                if kind == Kind::Event {
                    self.events_listed = true;
                    changed = true;
                    // The ESO Events list again when their watch was lost or too old for
                    // the server, which says the same of the Warning Events: their watch
                    // lists again after it. A refused one is left to its
                    // slow retries, and Events stay in their fallback, whose watches list
                    // again after it instead (`reconcile` starts them again; a refused
                    // one lists again on its own).
                    if self.warnings == Warnings::Refused {
                        let forbidden = self.forbidden_in.get(&Kind::Event);
                        self.running.retain(|key, task| {
                            let relist = key.kind == Kind::Event
                                && key.namespace.as_ref().is_some_and(|namespace| {
                                    !forbidden.is_some_and(|refused| refused.contains(namespace))
                                });
                            if relist {
                                task.abort();
                            }
                            !relist
                        });
                    } else {
                        self.warnings = Warnings::Read;
                        let warnings = WatchKey {
                            kind: Kind::Event,
                            namespace: None,
                            variant: Variant::Warnings,
                        };
                        if let Some(task) = self.running.remove(&warnings) {
                            task.abort();
                        }
                    }
                }
                if falling_back && !self.falls_back(kind) {
                    tracing::info!(
                        kind = kind.as_str(),
                        "cluster-wide watch listed: per-namespace watches stopped"
                    );
                    self.forbidden_in.remove(&kind);
                    self.withdraw_limits(kind);
                }
                if self.unreadable.remove(&kind) {
                    tracing::info!(kind = kind.as_str(), "watch listed: readable again");
                    self.withdraw_limits(kind);
                }
                if changed {
                    self.reconcile();
                }
            }
        }
    }

    /// The namespaced kinds watched namespace by namespace: their cluster-wide watch
    /// (for Events, either Event watch) is refused.
    fn fallback_kinds(&self) -> BTreeSet<Kind> {
        let mut kinds = self.refused.clone();
        if self.warnings != Warnings::Read {
            kinds.insert(Kind::Event);
        }
        kinds
    }

    /// Whether `kind` is watched namespace by namespace (see [`Self::fallback_kinds`]).
    fn falls_back(&self, kind: Kind) -> bool {
        self.fallback_kinds().contains(&kind)
    }

    /// Withdraws the limits sent for `kind` (rights, unreadable, namespace cap of its
    /// fallback): it is read cluster-wide again.
    fn withdraw_limits(&mut self, kind: Kind) {
        self.withdraw(kind, LimitSort::Rights);
        self.withdraw(kind, LimitSort::Cap);
    }

    /// Withdraws the limit of one sort, if it was sent for `kind`.
    fn withdraw(&mut self, kind: Kind, sort: LimitSort) {
        if self.limits_sent.remove(&(kind, sort)).is_some() {
            let update = EngineInput::Connection(ConnectionUpdate::Unlimited(kind, sort));
            let _ = self.inputs.send(update);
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
    /// told of an aborted watch (its namespace left the plan, or the cluster does not have
    /// its kind), so that its scope is no longer shown as current or counted
    /// (`Engine::unwatch`; the scope of a refused cluster-wide watch stays, with its
    /// refusal). The engine sees the refusals and
    /// lists of a cluster-wide scope in order, so it decides whether that scope covers
    /// the namespace (a refused one covers nothing; one that just listed, its note still
    /// on the way here, does). Only Events while the Warning watch is refused are
    /// flagged: the ESO Event list makes their scope live, yet nothing cluster-wide
    /// reads their Warning Events.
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
            if key.variant == Variant::Main {
                let scope = kd_api::Scope {
                    kind: key.kind,
                    namespace: key.namespace,
                };
                let refused_cluster_wide =
                    key.kind == Kind::Event && self.warnings == Warnings::Refused;
                let _ = self.inputs.send(EngineInput::Unwatched {
                    scope,
                    refused_cluster_wide,
                });
            }
        }
        for key in wanted {
            let finished = self.running.get(&key).is_some_and(JoinHandle::is_finished);
            if finished {
                self.running.remove(&key);
            }
            if !self.running.contains_key(&key) {
                let _ = self.inputs.send(EngineInput::Watched(kd_api::Scope {
                    kind: key.kind,
                    namespace: key.namespace.clone(),
                }));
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
            // Refused or not: a refused cluster-wide watch is tried again.
            wanted.insert(main(kind, None));
            if self.falls_back(kind) {
                for namespace in &fallback {
                    wanted.insert(main(kind, Some(namespace.clone())));
                }
            }
        }
        // Refused or not, like the others (unless the ESO Event watch is refused).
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

    /// The namespaces of the per-namespace fallback: the context namespace, the
    /// namespaces picked for every list, the configured list, then the namespaces of
    /// interest, within the cap.
    fn fallback_plan(&mut self) -> Vec<String> {
        let kinds = self.fallback_kinds();
        if kinds.is_empty() {
            return Vec::new();
        }
        let discovered: Vec<String> = self.interest.namespaces.iter().cloned().collect();
        let configured: Vec<String> = self
            .interest
            .picked
            .iter()
            .chain(&self.fallback_namespaces)
            .cloned()
            .collect();
        let plan = plan_namespaces(
            self.context_namespace.as_deref(),
            &configured,
            &discovered,
            self.namespace_cap,
        );
        let tracked = plan.tracked().to_vec();
        for kind in kinds {
            if plan.cap_notice().is_none() {
                self.withdraw(kind, LimitSort::Cap);
            }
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
        for namespace in &self.interest.namespaces {
            if !namespaces.contains(namespace) {
                namespaces.push(namespace.clone());
            }
        }
        if namespaces.len() > self.namespace_cap {
            let untracked = namespaces.split_off(self.namespace_cap);
            let total = namespaces.len() + untracked.len();
            self.send_cap(Kind::Secret, namespaces.len(), total, untracked);
        } else {
            self.withdraw(Kind::Secret, LimitSort::Cap);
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
        let fingerprint = format!("{limit:?}");
        let slot = (limit.kind, LimitSort::of(&limit.reason));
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
            refusal_retry: self.tuning.refusal_retry,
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
            refused: false,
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
    /// A cluster-wide watch of a namespaced kind whose refusal was sent: its later
    /// failures are held back until a list starts again (a Warning Event watch: all of
    /// it, until it is replaced).
    refused: bool,
}

impl WatchTask {
    async fn run(mut self, mut stream: kd_core::watch::WatchStream) {
        while let Some(event) = stream.next().await {
            if self.holds_back(&event) {
                if self.variant == Variant::Warnings && matches!(event, WatchEvent::InitDone) {
                    // The refused Warning watch listed again.
                    let _ = self.notes.send(WatchNote::WarningsListed);
                }
                continue;
            }
            let note = self.note_of(&event);
            let list = self.warning_list(&event);
            let event = match (self.variant, event) {
                // The Warning watch adds and updates Events; the list semantics belong to
                // the ESO Event watch, whose scope is the same.
                (Variant::Warnings, WatchEvent::InitStarted | WatchEvent::InitDone) => None,
                (Variant::Warnings, WatchEvent::InitApplied(object)) => {
                    Some(WatchEvent::Added(object))
                }
                (_, event) => Some(event),
            };
            if let Some(event) = event {
                let seq = self.seq.fetch_add(1, Ordering::SeqCst) + 1;
                let delta = event.into_delta(seq, system_now(), self.kind, self.namespace.clone());
                if self.inputs.send(EngineInput::Delta(delta)).is_err() {
                    return;
                }
            }
            if let Some(list) = list {
                let _ = self.inputs.send(EngineInput::Warnings(list));
            }
            if let Some(note) = note {
                let _ = self.notes.send(note);
            }
        }
    }

    /// Whether `event` is held back. A refused cluster-wide watch of a namespaced kind
    /// is tried again while its kind is watched per namespace: only its first refusal
    /// is sent, so the scope, the limit and the fallback stay as they are. The ESO
    /// Event watch and the other kinds send again from the next list on. A refused
    /// Warning Event watch sends nothing more: once it lists (noted), the ESO Event
    /// watch lists again and a new Warning watch replaces it.
    fn holds_back(&mut self, event: &WatchEvent) -> bool {
        if self.namespace.is_some() || !self.namespaced {
            return false;
        }
        if !self.refused {
            if let WatchEvent::Error(failure) = event {
                self.refused = failure.code == Code::RbacForbidden;
            }
            return false;
        }
        match (self.variant, event) {
            (Variant::Main, WatchEvent::InitStarted) => {
                self.refused = false;
                false
            }
            (Variant::Main, event) => matches!(event, WatchEvent::Error(_)),
            (Variant::Warnings, _) => true,
        }
    }

    /// What `event` says of the list of the Warning Events, if it is their watch. Another
    /// failure than a refusal says nothing of those held.
    fn warning_list(&self, event: &WatchEvent) -> Option<WarningList> {
        if self.variant != Variant::Warnings {
            return None;
        }
        match event {
            WatchEvent::InitStarted => Some(WarningList::Started),
            WatchEvent::InitDone => Some(WarningList::Read),
            WatchEvent::Error(failure) if failure.code == Code::RbacForbidden => {
                Some(WarningList::Refused)
            }
            _ => None,
        }
    }

    /// The note an event gives, if any.
    fn note_of(&self, event: &WatchEvent) -> Option<WatchNote> {
        match event {
            WatchEvent::Error(failure) if failure.code == Code::RbacForbidden => {
                match (&self.namespace, self.namespaced) {
                    (None, true) if self.variant == Variant::Warnings => {
                        Some(WatchNote::WarningsForbidden)
                    }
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
            WatchEvent::InitDone => Some(match (&self.namespace, self.variant) {
                (_, Variant::Warnings) => WatchNote::WarningsListed,
                (None, Variant::Main) => WatchNote::ClusterListed(self.kind),
                (Some(namespace), Variant::Main) => WatchNote::NamespaceListed {
                    kind: self.kind,
                    namespace: namespace.clone(),
                },
            }),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use kd_core::live::fake::FakeApiServer;

    use super::*;

    /// What the set told the engine of each kind's stopped watch in `namespace`: whether
    /// the cluster-wide scope covers nothing, though it may read live.
    fn unwatched_in(
        inputs: &crossbeam_channel::Receiver<EngineInput>,
        namespace: &str,
    ) -> BTreeMap<Kind, bool> {
        inputs
            .try_iter()
            .filter_map(|input| match input {
                EngineInput::Unwatched {
                    scope,
                    refused_cluster_wide,
                } if scope.namespace.as_deref() == Some(namespace) => {
                    Some((scope.kind, refused_cluster_wide))
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_engine_decides_whether_a_cluster_wide_list_covers_a_stopped_namespace() {
        // Pods are refused cluster-wide and watched in `payments`. The cluster-wide watch
        // lists: its `InitDone` reaches the engine before its `ClusterListed` note
        // reaches the set, and the selected Pod moves to `web` in between. The engine
        // already holds the Pods of `payments` from that list and must keep them: the
        // set leaves the decision to the engine, which sees the refusals and lists of
        // the cluster-wide scope in order. The one refusal the engine cannot see is the
        // Warning Event watch's while the ESO Event list makes the Event scope live.
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        // The watch tasks are spawned, never run.
        let _entered = runtime.enter();
        let (inputs, received) = crossbeam_channel::unbounded();
        let mut set = WatchSet::new(WatchSetParts {
            transport: Arc::new(FakeApiServer::new()),
            inputs,
            seq: Arc::new(AtomicU64::new(0)),
            tuning: LiveTuning::default(),
            eso: EsoApi::Absent,
            context: "dev".to_string(),
            context_namespace: None,
            fallback_namespaces: Vec::new(),
            namespace_cap: 10,
            identity: None,
        });
        let interest = |namespace: &str| Interest {
            namespaces: BTreeSet::from([namespace.to_string()]),
            picked: BTreeSet::new(),
        };
        set.set_interest(interest("payments"));
        set.handle_note(WatchNote::ClusterListed(Kind::Event));
        set.handle_note(WatchNote::ClusterForbidden(Kind::Pod));
        set.handle_note(WatchNote::WarningsForbidden);
        for kind in [Kind::Pod, Kind::Event] {
            let fallback = main(kind, Some("payments".to_string()));
            assert!(set.running.contains_key(&fallback), "{kind:?}");
        }

        set.set_interest(interest("web"));
        let stopped = unwatched_in(&received, "payments");
        assert_eq!(stopped.get(&Kind::Pod), Some(&false), "{stopped:?}");
        assert_eq!(stopped.get(&Kind::Event), Some(&true), "{stopped:?}");

        // The Warning watch listed: the ESO Event list that follows ends the fallback,
        // and the engine sees it in order too.
        set.handle_note(WatchNote::WarningsListed);
        set.set_interest(interest("payments"));
        let stopped = unwatched_in(&received, "web");
        assert_eq!(stopped.get(&Kind::Pod), Some(&false), "{stopped:?}");
        assert_eq!(stopped.get(&Kind::Event), Some(&false), "{stopped:?}");
    }

    /// The list of the Warning Events has no list semantics: what it says of its start and of
    /// its end are words of its own, around what it held.
    #[test]
    fn the_warning_events_say_when_their_list_was_read() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("runtime");
        let failure = |code: Code| {
            WatchEvent::Error(kd_core::live::WatchFailure {
                code,
                http_status: None,
                retry_in: None,
                permanent: false,
            })
        };
        let object = || {
            let event = r#"{"metadata":{"name":"web.1","namespace":"shop"}}"#;
            kd_core::live::RawObject::from_json(event).expect("JSON")
        };
        // What comes, `None` for a delta.
        let said = |variant: Variant, events: Vec<WatchEvent>| {
            let (inputs, received) = crossbeam_channel::unbounded();
            let (notes, _noted) = mpsc::unbounded_channel();
            let task = WatchTask {
                kind: Kind::Event,
                namespace: None,
                variant,
                namespaced: true,
                inputs,
                seq: Arc::new(AtomicU64::new(0)),
                notes,
                refused: false,
            };
            runtime.block_on(task.run(Box::pin(futures_util::stream::iter(events))));
            let word = |input| match input {
                EngineInput::Warnings(list) => Some(list),
                _ => None,
            };
            received.try_iter().map(word).collect::<Vec<_>>()
        };
        let read = || {
            let held = WatchEvent::InitApplied(object());
            vec![WatchEvent::InitStarted, held, WatchEvent::InitDone]
        };
        let (started, all) = (Some(WarningList::Started), Some(WarningList::Read));
        assert_eq!(said(Variant::Warnings, read()), [started, None, all]);
        assert_eq!(said(Variant::Main, read()), [None; 3], "External Secrets");
        let refused = Some(WarningList::Refused);
        for (code, words) in [
            (Code::RbacForbidden, vec![started, None, refused]),
            (Code::WatchError, vec![started, None]),
            (Code::WatchRelist, vec![started, None]),
        ] {
            let failed = vec![WatchEvent::InitStarted, failure(code)];
            assert_eq!(said(Variant::Warnings, failed), words, "{code:?}");
        }
    }

    /// The namespaces picked for every list are watched first when a cluster-wide
    /// watch is refused: within the cap, before the namespaces of interest, and their
    /// Secrets are not watched for it.
    #[test]
    fn the_namespaces_picked_come_first_in_a_refused_kind_fallback() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        // The watch tasks are spawned, never run.
        let _entered = runtime.enter();
        let (inputs, _received) = crossbeam_channel::unbounded();
        let mut set = WatchSet::new(WatchSetParts {
            transport: Arc::new(FakeApiServer::new()),
            inputs,
            seq: Arc::new(AtomicU64::new(0)),
            tuning: LiveTuning::default(),
            eso: EsoApi::Absent,
            context: "dev".to_string(),
            context_namespace: None,
            fallback_namespaces: Vec::new(),
            namespace_cap: 1,
            identity: None,
        });
        set.set_interest(Interest {
            namespaces: BTreeSet::from(["eso".to_string()]),
            picked: BTreeSet::from(["team-b".to_string()]),
        });
        set.handle_note(WatchNote::ClusterForbidden(Kind::Pod));
        assert!(
            set.running
                .contains_key(&main(Kind::Pod, Some("team-b".to_string())))
        );
        assert!(
            !set.running
                .contains_key(&main(Kind::Pod, Some("eso".to_string())))
        );
        assert!(
            !set.running
                .contains_key(&main(Kind::Secret, Some("team-b".to_string())))
        );
    }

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
