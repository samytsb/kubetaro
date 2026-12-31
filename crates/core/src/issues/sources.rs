//! The issues of the ESO objects (watches) and of the periodic readings of the live host
//! (Deployments, Nodes, claims, Argo CD Applications, cert-manager Certificates).

use kd_api::issues::{
    IssueArea, IssueList, IssueObject, IssueReason, IssueSeverity, IssueSource, ReplicaCount,
};
use kd_api::overview::{
    ApplicationState, CertificateState, KindReadings, Reading, certificate_fails,
};
use kd_api::resources::cert_manager::{SOON_MILLIS, URGENT_MILLIS};
use kd_api::rows::EsoSyncState;
use kd_api::{Code, Freshness, Kind, ObjectKey, Scope, UnixMillis};

use super::{Draft, issue_message, pod_freshness, resource_key};
use crate::model::condition::find_condition;
use crate::model::eso::StoreKind;
use crate::model::{ExternalSecret, FirstList, SecretStore, State, sync_state};

/// Words of a store message that tell an access denial.
const DENIAL_WORDS: &[&str] = &[
    "accessdenied",
    "access denied",
    "forbidden",
    "permission denied",
    "unauthorized",
    "not authorized",
];

/// Whether a message says the provider denied the access.
pub(crate) fn says_denied(message: &str) -> bool {
    let lower = message.to_lowercase();
    // The status, not a part of a request id, of an account number or of a time.
    let mut words = lower.split(|sign: char| !sign.is_alphanumeric() && !"-.".contains(sign));
    DENIAL_WORDS.iter().any(|word| lower.contains(word))
        || words.any(|word| word.trim_end_matches('.') == "403")
}

/// The issues of the ExternalSecrets (failing: critical; late: watched) and of the
/// stores that are not ready (critical; their failing ExternalSecrets are the objects
/// they affect).
pub(crate) fn eso_issues(state: &State, now: UnixMillis) -> Vec<Draft> {
    let mut drafts = Vec::new();
    for (key, external_secret) in &state.external_secrets {
        match sync_state(external_secret, now) {
            EsoSyncState::Failing => drafts.push(failing_external_secret(key, external_secret)),
            EsoSyncState::Late => drafts.push(late_external_secret(key, external_secret)),
            EsoSyncState::Synced | EsoSyncState::Unknown => {}
        }
    }
    for (key, store) in &state.secret_stores {
        if store.is_failing() {
            drafts.push(store_issue(state, key, store, now));
        }
    }
    drafts
}

fn failing_external_secret(key: &ObjectKey, external_secret: &ExternalSecret) -> Draft {
    let ready = external_secret.ready_condition();
    let cause = IssueObject {
        key: key.clone(),
        kind: Kind::ExternalSecret.as_str().to_string(),
        state: ready
            .and_then(|ready| ready.reason.as_ref())
            .map(|reason| reason.to_string()),
        message: ready
            .and_then(|ready| ready.message.as_ref())
            .and_then(|message| issue_message(message.as_str())),
        message_at: ready.and_then(|ready| ready.last_transition_at),
    };
    let mut draft = Draft::new(
        IssueReason::ExternalSecretFailing,
        IssueSeverity::Critical,
        IssueArea::ExternalSecrets,
        cause,
    );
    draft.issue.facts.last_sync_at = external_secret.status.refresh_time;
    draft.since_at(ready.and_then(|ready| ready.last_transition_at));
    draft.affect(
        key.clone(),
        Kind::ExternalSecret.as_str(),
        Some(IssueReason::ExternalSecretFailing),
    );
    draft.representative = Some(key.clone());
    draft
}

fn late_external_secret(key: &ObjectKey, external_secret: &ExternalSecret) -> Draft {
    let cause = IssueObject {
        key: key.clone(),
        kind: Kind::ExternalSecret.as_str().to_string(),
        state: external_secret
            .ready_condition()
            .and_then(|ready| ready.reason.as_ref())
            .map(|reason| reason.to_string()),
        message: None,
        message_at: None,
    };
    let mut draft = Draft::new(
        IssueReason::ExternalSecretLate,
        IssueSeverity::Watching,
        IssueArea::ExternalSecrets,
        cause,
    );
    let refreshed = external_secret.status.refresh_time;
    draft.issue.facts.last_sync_at = refreshed;
    // Late since the second refresh it missed.
    draft.since_at(
        refreshed
            .zip(external_secret.expected_interval_ms())
            .map(|(refreshed, interval)| refreshed + 2 * interval),
    );
    draft.affect(
        key.clone(),
        Kind::ExternalSecret.as_str(),
        Some(IssueReason::ExternalSecretLate),
    );
    draft
}

/// Whether `external_secret` (of `namespace`) reads from the store `key`.
fn reads_from(key: &ObjectKey, namespace: Option<&str>, external_secret: &ExternalSecret) -> bool {
    let Some(store) = external_secret.main_store() else {
        return false;
    };
    match key.kind {
        Kind::SecretStore => {
            store.kind == StoreKind::SecretStore
                && store.name.as_str() == key.name
                && namespace == key.namespace.as_deref()
        }
        Kind::ClusterSecretStore => {
            store.kind == StoreKind::ClusterSecretStore && store.name.as_str() == key.name
        }
        _ => false,
    }
}

fn store_issue(state: &State, key: &ObjectKey, store: &SecretStore, now: UnixMillis) -> Draft {
    let ready = find_condition(&store.conditions, "Ready");
    let message = ready
        .and_then(|ready| ready.message.as_ref())
        .and_then(|message| issue_message(message.as_str()));
    let provider = store.provider.as_ref().map(|provider| provider.to_string());
    let denied = message.as_deref().is_some_and(says_denied);
    let reason = if denied && provider.is_some() {
        IssueReason::SecretStoreDenied
    } else {
        IssueReason::SecretStoreNotReady
    };
    let cause = IssueObject {
        key: key.clone(),
        kind: key.kind.as_str().to_string(),
        state: ready
            .and_then(|ready| ready.reason.as_ref())
            .map(|reason| reason.to_string()),
        message,
        message_at: ready.and_then(|ready| ready.last_transition_at),
    };
    let mut draft = Draft::new(
        reason,
        IssueSeverity::Critical,
        IssueArea::ExternalSecrets,
        cause,
    );
    draft.issue.facts.provider = provider;
    draft.since_at(ready.and_then(|ready| ready.last_transition_at));
    for (dependant, external_secret) in &state.external_secrets {
        if reads_from(key, dependant.namespace.as_deref(), external_secret)
            && sync_state(external_secret, now) == EsoSyncState::Failing
        {
            draft.affect(
                dependant.clone(),
                Kind::ExternalSecret.as_str(),
                Some(IssueReason::ExternalSecretFailing),
            );
        }
    }
    if draft.objects.is_empty() {
        // No failing dependant: the store is its own affected object.
        draft.affect(key.clone(), key.kind.as_str(), Some(reason));
    }
    draft
}

/// The issues of the readings that were read (a pending, refused or failed reading
/// gives none).
pub(crate) fn reading_issues(readings: &KindReadings, now: UnixMillis) -> Vec<Draft> {
    let mut drafts = Vec::new();
    if let Some(deployments) = readings.deployments.value() {
        for deployment in &deployments.unavailable {
            let replicas = ReplicaCount {
                desired: deployment.desired,
                available: deployment.available,
            };
            if replicas.unavailable() == 0 {
                continue;
            }
            let severity = if deployment.available == 0 {
                IssueSeverity::Critical
            } else {
                IssueSeverity::NeedsAttention
            };
            let cause = IssueObject {
                key: deployment.key.clone(),
                kind: "Deployment".to_string(),
                state: Some(format!("{}/{}", deployment.available, deployment.desired)),
                message: None,
                message_at: None,
            };
            let mut draft = Draft::new(
                IssueReason::DeploymentUnavailable,
                severity,
                IssueArea::Workloads,
                cause,
            );
            draft.issue.facts.replicas = Some(replicas);
            draft.affect(deployment.key.clone(), "Deployment", None);
            drafts.push(draft);
        }
    }
    if let Some(nodes) = readings.nodes.value() {
        for name in &nodes.not_ready_nodes {
            let key = resource_key("", "nodes", None, name);
            let cause = IssueObject {
                key: key.clone(),
                kind: "Node".to_string(),
                state: Some("NotReady".to_string()),
                message: None,
                message_at: None,
            };
            let mut draft = Draft::new(
                IssueReason::NodeNotReady,
                IssueSeverity::Critical,
                IssueArea::Cluster,
                cause,
            );
            draft.affect(key, "Node", None);
            drafts.push(draft);
        }
    }
    if let Some(claims) = readings.persistent_volume_claims.value() {
        for key in &claims.pending_claims {
            let cause = IssueObject {
                key: key.clone(),
                kind: "PersistentVolumeClaim".to_string(),
                state: Some("Pending".to_string()),
                message: None,
                message_at: None,
            };
            let mut draft = Draft::new(
                IssueReason::ClaimPending,
                IssueSeverity::NeedsAttention,
                IssueArea::Storage,
                cause,
            );
            draft.affect(key.clone(), "PersistentVolumeClaim", None);
            drafts.push(draft);
        }
    }
    if let Some(applications) = readings.applications.value() {
        drafts.extend(applications.attention.iter().filter_map(application_issue));
    }
    if let Some(certificates) = readings.certificates.value() {
        drafts.extend(
            certificates
                .attention
                .iter()
                .filter_map(|certificate| certificate_issue(certificate, now)),
        );
    }
    drafts
}

/// The issue of an Application: degraded or missing is critical, out of sync needs
/// attention, progressing or suspended is watched.
fn application_issue(application: &ApplicationState) -> Option<Draft> {
    let health = application.health.as_deref();
    let sync = application.sync.as_deref();
    let (reason, severity, state) = match (health, sync) {
        (Some("Degraded"), _) => (
            IssueReason::ApplicationDegraded,
            IssueSeverity::Critical,
            "Degraded",
        ),
        (Some("Missing"), _) => (
            IssueReason::ApplicationMissing,
            IssueSeverity::Critical,
            "Missing",
        ),
        (_, Some("OutOfSync")) => (
            IssueReason::ApplicationOutOfSync,
            IssueSeverity::NeedsAttention,
            "OutOfSync",
        ),
        (Some("Progressing"), _) => (
            IssueReason::ApplicationProgressing,
            IssueSeverity::Watching,
            "Progressing",
        ),
        (Some("Suspended"), _) => (
            IssueReason::ApplicationSuspended,
            IssueSeverity::Watching,
            "Suspended",
        ),
        _ => return None,
    };
    let cause = IssueObject {
        key: application.key.clone(),
        kind: "Application".to_string(),
        state: Some(state.to_string()),
        message: None,
        message_at: None,
    };
    let mut draft = Draft::new(reason, severity, IssueArea::ArgoCd, cause);
    draft.issue.facts.sync.clone_from(&application.sync);
    draft.issue.facts.health.clone_from(&application.health);
    draft.affect(application.key.clone(), "Application", Some(reason));
    Some(draft)
}

/// The issue of a Certificate at `now`: expired or not ready is critical; ending within
/// 7 days needs attention ("cannot renew" when its renewal time passed); ending within
/// 30 days is watched.
fn certificate_issue(certificate: &CertificateState, now: UnixMillis) -> Option<Draft> {
    let left = certificate.not_after.map(|end| end - now);
    let renewal_due = certificate.renewal_at.is_some_and(|at| at <= now);
    // One that lives less than `before` its end was not there to expire.
    let expires_since = |before: i64| {
        let from = certificate.not_after.map(|end| end - before);
        from.map(|from| from.max(certificate.not_before.unwrap_or(from)))
    };
    let (reason, severity, since) = match left {
        Some(left) if left <= 0 => (
            IssueReason::CertificateExpired,
            IssueSeverity::Critical,
            certificate.not_after,
        ),
        _ if certificate_fails(certificate.ready.as_deref(), left) => (
            if certificate.never_issued {
                IssueReason::CertificateNeverIssued
            } else {
                IssueReason::CertificateNotReady
            },
            IssueSeverity::Critical,
            None,
        ),
        Some(left) if left < URGENT_MILLIS => {
            if renewal_due {
                (
                    IssueReason::CertificateRenewalOverdue,
                    IssueSeverity::NeedsAttention,
                    certificate.renewal_at,
                )
            } else {
                (
                    IssueReason::CertificateExpiring,
                    IssueSeverity::NeedsAttention,
                    expires_since(URGENT_MILLIS),
                )
            }
        }
        Some(left) if left < SOON_MILLIS => (
            IssueReason::CertificateExpiring,
            IssueSeverity::Watching,
            expires_since(SOON_MILLIS),
        ),
        _ => return None,
    };
    let cause = IssueObject {
        key: certificate.key.clone(),
        kind: "Certificate".to_string(),
        state: certificate.ready.clone(),
        message: certificate.message.as_deref().and_then(issue_message),
        message_at: None,
    };
    let mut draft = Draft::new(reason, severity, IssueArea::CertManager, cause);
    draft.issue.facts.expires_at = certificate.not_after;
    draft.issue.facts.renewal_at = certificate.renewal_at;
    draft.issue.facts.secret.clone_from(&certificate.secret);
    draft.since_at(since);
    draft.affect(certificate.key.clone(), "Certificate", Some(reason));
    if let Some(secret) = &certificate.secret {
        let key = ObjectKey {
            kind: Kind::Secret,
            namespace: certificate.key.namespace.clone(),
            name: secret.clone(),
        };
        draft.affect(key, "Secret", None);
    }
    Some(draft)
}

/// What the sources of a list answered, beside their issues.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Answers {
    /// [`IssueList::unreadable`]: the cluster-wide watches of Pods, ExternalSecrets and
    /// SecretStores (refused everywhere), and the readings.
    pub(crate) unreadable: Vec<IssueSource>,
    /// [`IssueList::failed`].
    pub(crate) failed: Vec<IssueSource>,
    /// [`IssueList::unanswered`].
    pub(crate) unanswered: Vec<IssueSource>,
    /// The Pods are the ones of the cache, or of a watch that fell silent ([`IssueList::pods`]).
    pub(crate) pods_dated: bool,
}

impl Answers {
    /// Those `list` was made from.
    pub(crate) fn of(list: &IssueList) -> Answers {
        Answers {
            unreadable: list.unreadable.clone(),
            failed: list.failed.clone(),
            unanswered: list.unanswered.clone(),
            pods_dated: list.pods.dated_at().is_some(),
        }
    }

    /// What the watches and the readings answered so far.
    pub(crate) fn now(state: &State, readings: &KindReadings) -> Answers {
        let mut answers = Answers::default();
        answers.note_watches(state);
        answers.note_reading(&readings.deployments, IssueSource::Deployments);
        answers.note_reading(&readings.nodes, IssueSource::Nodes);
        let claims = &readings.persistent_volume_claims;
        answers.note_reading(claims, IssueSource::PersistentVolumeClaims);
        answers.note_reading(&readings.applications, IssueSource::Applications);
        answers.note_reading(&readings.certificates, IssueSource::Certificates);
        answers
    }

    fn note_reading<T>(&mut self, reading: &Reading<T>, source: IssueSource) {
        match reading {
            Reading::Ready { .. } => {}
            Reading::Pending => self.unanswered.push(source),
            Reading::Forbidden { .. } => self.unreadable.push(source),
            // The cluster does not serve the kind: there is nothing to read.
            Reading::Failed { code, .. } if *code == Code::DetailNotFound => {}
            Reading::Failed { .. } => self.failed.push(source),
        }
    }

    fn note_watches(&mut self, state: &State) {
        let is_served = |kind: Kind| {
            kind == Kind::Pod
                || !(state.unserved.contains(&kind)
                    || state.unserved.contains(&Kind::ExternalSecret))
        };
        // A namespace that is read, or that may be, makes a refusal of the whole cluster one part
        // of it.
        let refused = |kind: Kind| {
            let is_within = |scope: &Scope| scope.kind == kind && scope.namespace.is_some();
            matches!(state.freshness_for(kind, None), Freshness::Forbidden { .. })
                && !state.awaited.keys().any(is_within)
                && !state
                    .freshness
                    .iter()
                    .any(|(scope, freshness)| is_within(scope) && freshness.is_live())
        };
        for (kind, source) in [
            (Kind::Pod, IssueSource::Pods),
            (Kind::ExternalSecret, IssueSource::ExternalSecrets),
            (Kind::SecretStore, IssueSource::SecretStores),
        ] {
            if is_served(kind) && refused(kind) {
                self.unreadable.push(source);
            }
        }
        for (scope, first) in &state.awaited {
            let source = match scope.kind {
                Kind::Pod => IssueSource::Pods,
                kind if !is_served(kind) => continue,
                Kind::ExternalSecret => IssueSource::ExternalSecrets,
                Kind::SecretStore | Kind::ClusterSecretStore => IssueSource::SecretStores,
                _ => continue,
            };
            let sources = match first {
                FirstList::Reading => &mut self.unanswered,
                FirstList::Failed => &mut self.failed,
            };
            if !sources.contains(&source) {
                sources.push(source);
            }
        }
        let pods = pod_freshness(state);
        self.pods_dated = pods.dated_at().is_some();
        // No watch of them started.
        let told = self.unanswered.contains(&IssueSource::Pods)
            || self.failed.contains(&IssueSource::Pods);
        if pods == Freshness::Untracked && !told {
            self.unanswered.push(IssueSource::Pods);
        }
    }
}
