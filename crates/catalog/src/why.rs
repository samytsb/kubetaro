//! The strings of the shared "Why?" component (Triage, the right pane of frame A1): its
//! header (the eyebrow, the cause headline, "Root cause" and "Affected"), the tags of
//! its nodes, the "⋯" menu of its actions, and the words of the Argo CD and
//! cert-manager adapters (the sentences of their nodes, their edges, their headlines).
//!
//! The chain of the core (a Pod, an ExternalSecret) keeps the phrases of the chain
//! panel ([`crate::keys`]); Kubernetes words (kinds, states such as `Degraded`,
//! `invalid`) are never translated.

/// Keys of the "Why?" component, so that the UI never spells a key by hand.
pub mod keys {
    /// "Critical": the eyebrow of a chain whose cause fails.
    pub const CRITICAL: &str = "why.critical";
    /// "Needs attention": the eyebrow of a chain whose cause is a warning.
    pub const ATTENTION: &str = "why.attention";
    /// "since {time}" in the eyebrow.
    pub const SINCE: &str = "why.since";
    /// "Affected": the label of the count of objects under the cause.
    pub const AFFECTED: &str = "why.affected";
    /// "{count} object(s)" (counted).
    pub const OBJECTS: &str = "why.objects";
    /// "Probable cause": the tag of a cause the core is not sure about.
    pub const PROBABLE_CAUSE: &str = "why.probable_cause";
    /// "Start": the tag of the starting point.
    pub const START: &str = "why.start";
    /// "Start · +{count} {kinds}": the starting point with siblings in the same state.
    pub const START_MORE: &str = "why.start_more";
    /// "Open a shell": the exec entry of the "⋯" menu (protected).
    pub const OPEN_SHELL: &str = "why.open_shell";
    /// "{label}: {value}": a line of a key/value block in the copied chain.
    pub const LABEL_VALUE: &str = "why.label_value";

    /// "{count} managed resource(s) not synced or not healthy" (counted).
    pub const ARGO_APP: &str = "why.argo.app";
    /// "Every managed resource is synced and healthy".
    pub const ARGO_APP_FINE: &str = "why.argo.app_fine";
    /// "Sync": the kind word of the node of the last sync (not a Kubernetes kind).
    pub const ARGO_SYNC: &str = "why.argo.sync";
    /// "The last sync failed".
    pub const ARGO_SYNC_FAILED: &str = "why.argo.sync_failed";
    /// "Argo CD reports {condition}".
    pub const ARGO_SYNC_CONDITION: &str = "why.argo.sync_condition";
    /// "Not in the cluster": a resource `Missing`.
    pub const ARGO_RES_MISSING: &str = "why.argo.res_missing";
    /// "Not healthy": a resource `Degraded`.
    pub const ARGO_RES_DEGRADED: &str = "why.argo.res_degraded";
    /// "Still progressing": a resource `Progressing`.
    pub const ARGO_RES_PROGRESSING: &str = "why.argo.res_progressing";
    /// "Suspended": a resource `Suspended`.
    pub const ARGO_RES_SUSPENDED: &str = "why.argo.res_suspended";
    /// "Differs from what Git declares": a resource `OutOfSync`.
    pub const ARGO_RES_OUT_OF_SYNC: &str = "why.argo.res_out_of_sync";
    /// "manages": the Application manages a resource.
    pub const ARGO_EDGE_MANAGES: &str = "why.argo.edge_manages";
    /// "last sync": the Application and its last sync.
    pub const ARGO_EDGE_LAST_SYNC: &str = "why.argo.edge_last_sync";
    /// "applies": the sync applies a resource.
    pub const ARGO_EDGE_APPLIES: &str = "why.argo.edge_applies";
    /// "{kind} {name} is {state}": the headline of a resource cause.
    pub const ARGO_HEADLINE_RESOURCE: &str = "why.argo.headline_resource";
    /// "The last sync of {name} failed".
    pub const ARGO_HEADLINE_SYNC: &str = "why.argo.headline_sync";
    /// "Argo CD reports {condition} for {name}".
    pub const ARGO_HEADLINE_CONDITION: &str = "why.argo.headline_condition";
    /// "{name} is {state}": the Application is its own cause.
    pub const ARGO_HEADLINE_APP: &str = "why.argo.headline_app";
    /// "Condition": the kind word of a node of a condition that is not about the sync
    /// (`InvalidSpecError`, `OrphanedResourceWarning`).
    pub const ARGO_CONDITION: &str = "why.argo.condition";
    /// "reports": the Application and one of its conditions.
    pub const ARGO_EDGE_REPORTS: &str = "why.argo.edge_reports";
    /// "Argo CD doesn't know its sync or health": an Application `Unknown`.
    pub const ARGO_APP_UNKNOWN: &str = "why.argo.app_unknown";
    /// "Argo CD doesn't know its sync": its health is known.
    pub const ARGO_APP_SYNC_UNKNOWN: &str = "why.argo.app_sync_unknown";
    /// "Argo CD doesn't know its health": its sync is known.
    pub const ARGO_APP_HEALTH_UNKNOWN: &str = "why.argo.app_health_unknown";
    /// "{name} is synced and healthy": the title of the copy of a quiet "Why?".
    pub const ARGO_FINE_HEADING: &str = "why.argo.fine_heading";
    /// "The last sync failed · {time}": the last sync, when it ended.
    pub const ARGO_SYNC_FAILED_AT: &str = "why.argo.sync_failed_at";
    /// "A sync is running": the last sync while it runs, without a message.
    pub const ARGO_SYNC_RUNNING: &str = "why.argo.sync_running";
    /// "{name} is syncing": the headline while a sync runs and nothing failed.
    pub const ARGO_HEADLINE_RUNNING: &str = "why.argo.headline_running";
    /// "Argo CD can't compare the app with its source": the last sync as the cause of a
    /// `ComparisonError`.
    pub const ARGO_COMPARISON_ERROR: &str = "why.argo.comparison_error";
    /// "Argo CD can't sync the app": the last sync as the cause of a `SyncError`.
    pub const ARGO_SYNC_ERROR: &str = "why.argo.sync_error";
    /// "A condition of the Application": a condition node that is the cause.
    pub const ARGO_CONDITION_PLAIN: &str = "why.argo.condition_plain";
    /// "Argo CD also reports {condition}": a condition that is not the cause, as a line
    /// under the chain.
    pub const ARGO_ALSO_REPORTS: &str = "why.argo.also_reports";

    /// "last {time}": the time of the last failed issuance.
    pub const CERT_LAST: &str = "why.cert.last";
    /// "Approved".
    pub const CERT_APPROVED: &str = "why.cert.approved";
    /// "Denied".
    pub const CERT_DENIED: &str = "why.cert.denied";
    /// "Not approved yet".
    pub const CERT_UNAPPROVED: &str = "why.cert.unapproved";
    /// "The ACME order of this request".
    pub const CERT_ORDER: &str = "why.cert.order";
    /// "Proves control of {domain}".
    pub const CERT_CHALLENGE: &str = "why.cert.challenge";
    /// "requests": the Certificate and its CertificateRequest.
    pub const CERT_EDGE_REQUESTS: &str = "why.cert.edge_requests";
    /// "The ACME challenge for {domain} fails".
    pub const CERT_HEADLINE_CHALLENGE: &str = "why.cert.headline_challenge";
    /// "The ACME order of {name} fails".
    pub const CERT_HEADLINE_ORDER: &str = "why.cert.headline_order";
    /// "The CertificateRequest {name} was denied".
    pub const CERT_HEADLINE_REQUEST: &str = "why.cert.headline_request";
    /// "{name} can't be issued".
    pub const CERT_HEADLINE_ISSUING: &str = "why.cert.headline_issuing";
    /// "{name} expires in {duration}".
    pub const CERT_HEADLINE_EXPIRES: &str = "why.cert.headline_expires";
    /// "{name} expired {duration} ago".
    pub const CERT_HEADLINE_EXPIRED: &str = "why.cert.headline_expired";
    /// "{name} isn't ready".
    pub const CERT_HEADLINE_NOT_READY: &str = "why.cert.headline_not_ready";
    /// "The CertificateRequest {name} isn't ready": a request that needs attention
    /// while the issuance fails ("Failed to sign…", not approved yet).
    pub const CERT_HEADLINE_REQUEST_NOT_READY: &str = "why.cert.headline_request_not_ready";
    /// "{name} is ready": a Certificate without a cause whose expiry is not known.
    pub const CERT_HEADLINE_READY: &str = "why.cert.headline_ready";
    /// "{name} is ready and far from expiry": the title of the copy of a quiet "Why?".
    pub const CERT_FINE_HEADING: &str = "why.cert.fine_heading";
    /// "The renewal of {name} is overdue by {duration}": a Certificate far from expiry
    /// that cert-manager did not renew in time.
    pub const CERT_HEADLINE_RENEWAL_LATE: &str = "why.cert.headline_renewal_late";
    /// "Issuance under way": the title of the steps of the issuance that runs, under a
    /// Certificate that is its own cause.
    pub const CERT_ISSUANCE: &str = "why.cert.issuance";

    /// "Forbidden": a table of the chain the identity may not list.
    pub const READ_FORBIDDEN: &str = "why.read_forbidden";
    /// "Can't read": a table of the chain whose read failed.
    pub const READ_FAILED: &str = "why.read_failed";
    /// "Not served": a kind the cluster does not serve.
    pub const READ_UNAVAILABLE: &str = "why.read_unavailable";
    /// "Reading…": a table of the chain not read yet.
    pub const READ_LOADING: &str = "why.read_loading";
}

/// Every key of this file (counted keys without their suffix).
pub const ALL_KEYS: &[&str] = &[
    keys::CRITICAL,
    keys::ATTENTION,
    keys::SINCE,
    keys::AFFECTED,
    keys::OBJECTS,
    keys::PROBABLE_CAUSE,
    keys::START,
    keys::START_MORE,
    keys::OPEN_SHELL,
    keys::LABEL_VALUE,
    keys::ARGO_APP,
    keys::ARGO_APP_FINE,
    keys::ARGO_SYNC,
    keys::ARGO_SYNC_FAILED,
    keys::ARGO_SYNC_CONDITION,
    keys::ARGO_RES_MISSING,
    keys::ARGO_RES_DEGRADED,
    keys::ARGO_RES_PROGRESSING,
    keys::ARGO_RES_SUSPENDED,
    keys::ARGO_RES_OUT_OF_SYNC,
    keys::ARGO_EDGE_MANAGES,
    keys::ARGO_EDGE_LAST_SYNC,
    keys::ARGO_EDGE_APPLIES,
    keys::ARGO_HEADLINE_RESOURCE,
    keys::ARGO_HEADLINE_SYNC,
    keys::ARGO_HEADLINE_CONDITION,
    keys::ARGO_HEADLINE_APP,
    keys::ARGO_CONDITION,
    keys::ARGO_EDGE_REPORTS,
    keys::ARGO_APP_UNKNOWN,
    keys::ARGO_APP_SYNC_UNKNOWN,
    keys::ARGO_APP_HEALTH_UNKNOWN,
    keys::ARGO_FINE_HEADING,
    keys::ARGO_SYNC_FAILED_AT,
    keys::ARGO_SYNC_RUNNING,
    keys::ARGO_HEADLINE_RUNNING,
    keys::ARGO_COMPARISON_ERROR,
    keys::ARGO_SYNC_ERROR,
    keys::ARGO_CONDITION_PLAIN,
    keys::ARGO_ALSO_REPORTS,
    keys::CERT_LAST,
    keys::CERT_APPROVED,
    keys::CERT_DENIED,
    keys::CERT_UNAPPROVED,
    keys::CERT_ORDER,
    keys::CERT_CHALLENGE,
    keys::CERT_EDGE_REQUESTS,
    keys::CERT_HEADLINE_CHALLENGE,
    keys::CERT_HEADLINE_ORDER,
    keys::CERT_HEADLINE_REQUEST,
    keys::CERT_HEADLINE_ISSUING,
    keys::CERT_HEADLINE_EXPIRES,
    keys::CERT_HEADLINE_EXPIRED,
    keys::CERT_HEADLINE_NOT_READY,
    keys::CERT_HEADLINE_REQUEST_NOT_READY,
    keys::CERT_HEADLINE_READY,
    keys::CERT_FINE_HEADING,
    keys::CERT_HEADLINE_RENEWAL_LATE,
    keys::CERT_ISSUANCE,
    keys::READ_FORBIDDEN,
    keys::READ_FAILED,
    keys::READ_UNAVAILABLE,
    keys::READ_LOADING,
];
