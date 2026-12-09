//! The ESO branch of a chain: the ExternalSecrets that write a Secret, and their stores
//! (the edges ExternalSecret to Secret and ExternalSecret to store).

use kd_api::chain::{Certainty, TrackSeverity};
use kd_api::codes::param;
use kd_api::rows::EsoSyncState;
use kd_api::{Code, Freshness, Kind, ObjectKey, Params, UnixMillis};

use crate::model::eso::{CreationPolicy, SourceRef, StoreKind, StoreRef};
use crate::model::{ExternalSecret, SecretMeta, SecretStore, State, sync_state};

use super::draft::{ChainDraft, EdgeDraft, Finding, FixDraft, NodeDraft, fix};
use super::evidence::{raw_text, reason_text};
use super::lookup::{Presence, lookup, node_freshness, scope_is_certain};

/// The state of the store an ExternalSecret reads from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StoreHealth {
    /// The store is ready (or has no `Ready=False` condition).
    Ready,
    /// The store has `Ready=False`.
    NotReady,
    /// The store does not exist.
    Absent,
    /// The store cannot be read (403).
    Forbidden,
    /// The store could not be decoded.
    Undecoded,
    /// No source covers the store and it was not found: nothing is known.
    Untracked,
}

impl StoreHealth {
    /// Whether the store belongs on a track (it may be the cause).
    fn is_suspect(self) -> bool {
        matches!(
            self,
            StoreHealth::NotReady
                | StoreHealth::Absent
                | StoreHealth::Forbidden
                | StoreHealth::Undecoded
        )
    }
}

/// The store of an ExternalSecret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StoreLink {
    /// Key of the store (SecretStore or ClusterSecretStore).
    pub key: ObjectKey,
    /// Its state.
    pub health: StoreHealth,
}

/// One ExternalSecret of a chain and its store.
#[derive(Debug, Clone)]
pub(crate) struct EsoBranch<'a> {
    /// Key of the ExternalSecret.
    pub key: ObjectKey,
    /// The ExternalSecret.
    pub external_secret: &'a ExternalSecret,
    /// The ExternalSecret has `Ready=False`.
    pub failing: bool,
    /// Its store, when the store kind is known.
    pub store: Option<StoreLink>,
}

impl EsoBranch<'_> {
    /// The upstream part of a track through this ExternalSecret, cause first: the store
    /// when it is suspect, then the ExternalSecret.
    pub fn upstream(&self) -> Vec<ObjectKey> {
        let mut path = Vec::new();
        if let Some(store) = self
            .store
            .as_ref()
            .filter(|store| store.health.is_suspect())
        {
            path.push(store.key.clone());
        }
        path.push(self.key.clone());
        path
    }

    /// The fixes this branch suggests when the Secret it writes is wrong: inspect the
    /// store when it is not ready, check the permission when it is forbidden, else
    /// inspect the remote key when the ExternalSecret fails.
    pub fn fixes(&self, key: Option<&str>) -> Vec<FixDraft> {
        if let Some(store) = &self.store {
            match store.health {
                StoreHealth::NotReady | StoreHealth::Absent => {
                    return vec![inspect_store_fix(&store.key)];
                }
                StoreHealth::Forbidden => return vec![check_can_i_fix(&store.key)],
                _ => {}
            }
        }
        if self.failing {
            return vec![self.inspect_remote_key_fix(key)];
        }
        Vec::new()
    }

    /// The "inspect the remote key" fix of this ExternalSecret.
    pub fn inspect_remote_key_fix(&self, key: Option<&str>) -> FixDraft {
        let mut draft = fix(Code::FixInspectRemoteKey, &object_params(&self.key));
        if let Some(key) = key {
            draft.params.insert(param::KEY.to_string(), key.to_string());
        }
        draft
    }

    /// Whether this branch may be the cause of a problem: the ExternalSecret fails, or
    /// its store is suspect (not ready, absent, forbidden or undecoded).
    pub fn is_suspect(&self) -> bool {
        let store_is_suspect = self
            .store
            .as_ref()
            .is_some_and(|store| store.health.is_suspect());
        self.failing || store_is_suspect
    }

    /// The fixes of an ExternalSecret that never reported its state (no `Ready`
    /// condition): those of [`Self::fixes`], else inspect its store, else inspect the
    /// remote key.
    pub fn unknown_state_fixes(&self) -> Vec<FixDraft> {
        let fixes = self.fixes(None);
        if !fixes.is_empty() {
            return fixes;
        }
        match &self.store {
            Some(store) => vec![inspect_store_fix(&store.key)],
            None => vec![self.inspect_remote_key_fix(None)],
        }
    }

    /// Whether an entry of `spec.data[]` or `spec.dataFrom[]` uses its own store or a
    /// generator, which the chain does not track.
    pub fn has_per_entry_sources(&self) -> bool {
        let external_secret = self.external_secret;
        let data = external_secret
            .data
            .iter()
            .any(|entry| uses_own_source(entry.source_ref.as_ref()));
        let data_from = external_secret
            .data_from
            .iter()
            .any(|entry| uses_own_source(entry.source_ref.as_ref()));
        data || data_from
    }
}

fn uses_own_source(source_ref: Option<&SourceRef>) -> bool {
    source_ref.is_some_and(|source| source.store_ref.is_some() || source.generator_ref.is_some())
}

/// The ExternalSecrets that write the Secret `secret_key`, sorted: those whose target
/// name is the Secret name and whose `creationPolicy` is not `None`, plus the one named
/// by an ownerReference of the Secret.
pub(crate) fn writers_of<'a>(
    state: &'a State,
    secret_key: &ObjectKey,
    secret: Option<&SecretMeta>,
) -> Vec<(ObjectKey, &'a ExternalSecret)> {
    let mut writers: Vec<(ObjectKey, &ExternalSecret)> =
        external_secrets_of_namespace(state, secret_key)
            .filter(|(_, external_secret)| writes_by_name(external_secret, &secret_key.name))
            .map(|(key, external_secret)| (key.clone(), external_secret))
            .collect();
    for owner in secret
        .into_iter()
        .flat_map(|secret| &secret.meta.owner_references)
    {
        if owner.kind.as_str() != Kind::ExternalSecret.as_str() {
            continue;
        }
        let owner_key = external_secret_key(secret_key, &owner.name);
        if let Some(external_secret) = state.external_secrets.get(&owner_key)
            && external_secret.target.creation_policy != CreationPolicy::None
        {
            writers.push((owner_key, external_secret));
        }
    }
    writers.sort_by(|first, second| first.0.cmp(&second.0));
    writers.dedup_by(|first, second| first.0 == second.0);
    writers
}

/// The ExternalSecrets that may write the Secret `secret_key` when the ExternalSecrets of
/// its namespace cannot be read (403), sorted; empty when they can be read.
///
/// They are inferred from what the chain can see: the ownerReferences
/// of kind ExternalSecret of the Secret, else an ExternalSecret named like the Secret
/// (`spec.target.name` defaults to the name of the ExternalSecret).
pub(crate) fn forbidden_writers(
    state: &State,
    secret_key: &ObjectKey,
    secret: Option<&SecretMeta>,
) -> Vec<ObjectKey> {
    let scope_freshness =
        state.freshness_for(Kind::ExternalSecret, secret_key.namespace.as_deref());
    if !matches!(scope_freshness, Freshness::Forbidden { .. }) {
        return Vec::new();
    }
    let mut writers: Vec<ObjectKey> = secret
        .into_iter()
        .flat_map(|secret| &secret.meta.owner_references)
        .filter(|owner| owner.kind.as_str() == Kind::ExternalSecret.as_str())
        .map(|owner| external_secret_key(secret_key, &owner.name))
        .collect();
    if writers.is_empty() {
        writers.push(external_secret_key(secret_key, &secret_key.name));
    }
    writers.sort();
    writers.dedup();
    writers
}

/// The key of the ExternalSecret `name` in the namespace of `secret_key`.
fn external_secret_key(secret_key: &ObjectKey, name: &str) -> ObjectKey {
    ObjectKey {
        kind: Kind::ExternalSecret,
        namespace: secret_key.namespace.clone(),
        name: name.to_string(),
    }
}

/// Whether an ExternalSecret with `creationPolicy: None` names the Secret `secret_key`.
pub(crate) fn has_unmanaged_target(state: &State, secret_key: &ObjectKey) -> bool {
    external_secrets_of_namespace(state, secret_key).any(|(_, external_secret)| {
        external_secret.target.creation_policy == CreationPolicy::None
            && external_secret.target_secret_name().as_str() == secret_key.name
    })
}

fn writes_by_name(external_secret: &ExternalSecret, secret_name: &str) -> bool {
    external_secret.target.creation_policy != CreationPolicy::None
        && external_secret.target_secret_name().as_str() == secret_name
}

/// The ExternalSecrets of the namespace of `key`, in key order.
fn external_secrets_of_namespace<'a>(
    state: &'a State,
    key: &ObjectKey,
) -> impl Iterator<Item = (&'a ObjectKey, &'a ExternalSecret)> {
    let first = ObjectKey {
        kind: Kind::ExternalSecret,
        namespace: key.namespace.clone(),
        name: String::new(),
    };
    let namespace = key.namespace.clone();
    state
        .external_secrets
        .range(first..)
        .take_while(move |(candidate, _)| candidate.namespace == namespace)
}

/// The reason of an ExternalSecret node, from its sync state.
///
/// The chain of an ExternalSecret without a `Ready` condition also gets a warning track,
/// so it never says "no anomaly".
pub(crate) fn external_secret_reason(external_secret: &ExternalSecret, now: UnixMillis) -> Code {
    match sync_state(external_secret, now) {
        EsoSyncState::Synced => Code::ReasonSynced,
        EsoSyncState::Late => Code::ReasonSyncLate,
        EsoSyncState::Failing => Code::ReasonSyncFailed,
        EsoSyncState::Unknown => Code::ReasonSyncUnknown,
    }
}

/// Adds the node of an ExternalSecret, its store node and the edge between them, and
/// returns the branch.
pub(crate) fn add_eso_branch<'a>(
    draft: &mut ChainDraft,
    state: &'a State,
    key: &ObjectKey,
    external_secret: &'a ExternalSecret,
    now: UnixMillis,
) -> EsoBranch<'a> {
    draft.cross_object(key);
    let mut node = NodeDraft::new(
        key.clone(),
        external_secret_reason(external_secret, now),
        node_freshness(state, key, &Presence::Present(external_secret), now),
    );
    if let Some(ready) = external_secret.ready_condition() {
        node.raw_message = raw_text(ready.message.as_ref());
        node.message_at = ready.last_transition_at;
        node.condition_reason = reason_text(ready.reason.as_ref());
    }
    draft.add_node(node);

    let store = external_secret
        .main_store()
        .and_then(|store_ref| store_key(key.namespace.as_deref(), store_ref))
        .map(|store_key| add_store_node(draft, state, &store_key, now));
    if let Some(store) = &store {
        draft.add_edge(EdgeDraft::plain(key, &store.key, Code::EdgeReadsFromStore));
    }
    EsoBranch {
        key: key.clone(),
        external_secret,
        failing: sync_state(external_secret, now) == EsoSyncState::Failing,
        store,
    }
}

/// The key of the store named by `spec.secretStoreRef`, `None` for an unknown kind.
fn store_key(namespace: Option<&str>, store_ref: &StoreRef) -> Option<ObjectKey> {
    let name = store_ref.name.as_str();
    match &store_ref.kind {
        StoreKind::SecretStore => Some(ObjectKey {
            kind: Kind::SecretStore,
            namespace: namespace.map(str::to_string),
            name: name.to_string(),
        }),
        StoreKind::ClusterSecretStore => Some(ObjectKey::cluster(Kind::ClusterSecretStore, name)),
        StoreKind::Other(_) => None,
    }
}

fn add_store_node(
    draft: &mut ChainDraft,
    state: &State,
    store_key: &ObjectKey,
    now: UnixMillis,
) -> StoreLink {
    draft.cross_object(store_key);
    let presence = lookup(state, &state.secret_stores, store_key);
    let freshness = node_freshness(state, store_key, &presence, now);
    let (health, mut node) = match &presence {
        Presence::Present(store) => present_store(store_key, store, freshness),
        Presence::Absent if freshness == Freshness::Untracked => (
            StoreHealth::Untracked,
            NodeDraft::new(store_key.clone(), Code::ReasonObjectAbsent, freshness),
        ),
        Presence::Absent => (
            StoreHealth::Absent,
            NodeDraft::new(store_key.clone(), Code::ReasonObjectAbsent, freshness),
        ),
        Presence::Forbidden => (
            StoreHealth::Forbidden,
            NodeDraft::new(store_key.clone(), Code::ReasonObjectForbidden, freshness),
        ),
        Presence::Undecoded { .. } => (
            StoreHealth::Undecoded,
            NodeDraft::new(store_key.clone(), Code::ReasonObjectUndecoded, freshness),
        ),
    };
    if let Presence::Undecoded { api_version } = presence {
        node.undecoded_version = api_version.map(str::to_string);
    }
    draft.add_node(node);
    StoreLink {
        key: store_key.clone(),
        health,
    }
}

fn present_store(
    store_key: &ObjectKey,
    store: &SecretStore,
    freshness: Freshness,
) -> (StoreHealth, NodeDraft) {
    let (health, reason) = if store.is_failing() {
        (StoreHealth::NotReady, Code::ReasonStoreNotReady)
    } else {
        (StoreHealth::Ready, Code::ReasonStoreReady)
    };
    let mut node = NodeDraft::new(store_key.clone(), reason, freshness);
    let ready = store
        .conditions
        .iter()
        .find(|condition| condition.condition_type.as_str() == "Ready");
    if let Some(ready) = ready {
        node.raw_message = raw_text(ready.message.as_ref());
        node.message_at = ready.last_transition_at;
        node.condition_reason = reason_text(ready.reason.as_ref());
    }
    (health, node)
}

/// Records the findings of the upstream part of a branch: a store that is not ready, a
/// store that cannot be read, and entries that use their own store. Each track goes
/// through the branch and then through `downstream` (down to the starting point).
pub(crate) fn add_branch_findings(
    draft: &mut ChainDraft,
    state: &State,
    branch: &EsoBranch<'_>,
    downstream: &[ObjectKey],
    store_severity: TrackSeverity,
) {
    let mut path = branch.upstream();
    path.extend_from_slice(downstream);
    if let Some(store) = &branch.store {
        let store_finding = match store.health {
            StoreHealth::NotReady | StoreHealth::Absent => Some(Finding {
                rule: Code::RuleStoreNotReady,
                severity: store_severity,
                certainty: scope_certainty(state, &store.key),
                blamed: store.key.clone(),
                params: Params::new(),
                path: path.clone(),
                fixes: vec![inspect_store_fix(&store.key)],
            }),
            StoreHealth::Forbidden => {
                Some(forbidden_finding(&store.key, store_severity, path.clone()))
            }
            _ => None,
        };
        if let Some(finding) = store_finding {
            draft.add_finding(finding);
        }
    }
    if branch.failing && branch.has_per_entry_sources() {
        draft.add_finding(Finding {
            rule: Code::RuleStorePerEntryUntracked,
            severity: TrackSeverity::Warning,
            certainty: scope_certainty(state, &branch.key),
            blamed: branch.key.clone(),
            params: Params::new(),
            path,
            fixes: Vec::new(),
        });
    }
}

/// The finding of a link that cannot be read (403): a probable lead that does not block
/// the rest of the chain.
pub(crate) fn forbidden_finding(
    key: &ObjectKey,
    severity: TrackSeverity,
    path: Vec<ObjectKey>,
) -> Finding {
    let check = check_can_i_fix(key);
    Finding {
        rule: Code::RuleLinkForbidden,
        severity,
        certainty: Certainty::Probable,
        blamed: key.clone(),
        params: check
            .params
            .iter()
            .filter(|(name, _)| name.as_str() != param::NAMESPACE)
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect(),
        path,
        fixes: vec![check],
    }
}

/// Certain when the source scope of `key` proves what it shows.
pub(crate) fn scope_certainty(state: &State, key: &ObjectKey) -> Certainty {
    if scope_is_certain(state, key.kind, key.namespace.as_deref()) {
        Certainty::Certain
    } else {
        Certainty::Probable
    }
}

/// `namespace` (when namespaced) and `name` parameters of an object.
pub(crate) fn object_params(key: &ObjectKey) -> Vec<(&str, &str)> {
    let mut pairs = Vec::new();
    if let Some(namespace) = &key.namespace {
        pairs.push((param::NAMESPACE, namespace.as_str()));
    }
    pairs.push((param::NAME, key.name.as_str()));
    pairs
}

fn inspect_store_fix(store_key: &ObjectKey) -> FixDraft {
    let mut pairs = vec![
        (param::STORE, store_key.name.as_str()),
        (param::STORE_KIND, store_key.kind.as_str()),
    ];
    if let Some(namespace) = &store_key.namespace {
        pairs.push((param::NAMESPACE, namespace.as_str()));
    }
    fix(Code::FixInspectStore, &pairs)
}

/// `kubectl auth can-i get <resource> [-n <namespace>]` for an object that cannot be read.
pub(crate) fn check_can_i_fix(key: &ObjectKey) -> FixDraft {
    let mut pairs = vec![
        (param::VERB, "get"),
        (param::RESOURCE, resource_name(key.kind)),
    ];
    if let Some(namespace) = &key.namespace {
        pairs.push((param::NAMESPACE, namespace.as_str()));
    }
    fix(Code::FixCheckCanI, &pairs)
}

/// The API resource name of a kind, as `kubectl auth can-i` takes it.
fn resource_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Pod => "pods",
        Kind::ExternalSecret => "externalsecrets",
        Kind::SecretStore => "secretstores",
        Kind::ClusterSecretStore => "clustersecretstores",
        Kind::Secret => "secrets",
        Kind::ConfigMap => "configmaps",
        Kind::Event => "events",
        Kind::Owner | Kind::Resource(_) => "pods",
    }
}
