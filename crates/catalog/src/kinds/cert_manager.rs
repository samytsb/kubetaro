//! The strings of cert-manager: the sidebar labels of its kinds, the labels of the
//! summary fields of a Certificate and of an issuer (`kinds.field.cert_…`, emitted by
//! kd-core), and the texts of their table and of their "Why?" (`kinds.cert.…`). The states of
//! cert-manager (`True`, `False`, `Expired`, `valid`…) are its own and never
//! translated.

/// Keys of the Certificates (their table, their "Why?").
pub mod keys {
    /// "cert-manager": the area of an issue (the Issues screen).
    pub const TITLE: &str = "kinds.cert.title";
    /// "Prêt".
    pub const READY_TRUE: &str = "kinds.cert.ready_true";
    /// "Pas prêt".
    pub const READY_FALSE: &str = "kinds.cert.ready_false";
    /// "Prêt · inconnu".
    pub const READY_UNKNOWN: &str = "kinds.cert.ready_unknown";
    /// "Non émis": no `notAfter` yet.
    pub const EXPIRY_NONE: &str = "kinds.cert.expiry_none";
    /// "Lecture du certificat…".
    pub const WHY_LOADING: &str = "kinds.cert.why_loading";
    /// "Prêt et loin de l'expiration : rien à signaler.".
    pub const WHY_FINE: &str = "kinds.cert.why_fine";
    /// "Expire dans {duration}".
    pub const EXPIRES_IN: &str = "kinds.cert.expires_in";
    /// "Expiré depuis {duration}".
    pub const EXPIRED_SINCE: &str = "kinds.cert.expired_since";
    /// "Renouvellement attendu depuis {duration}": the renewal time is past (the
    /// renewal runs, or fails).
    pub const RENEWAL_LATE: &str = "kinds.cert.renewal_late";
    /// "{count} échec d'émission d'affilée" (counted).
    pub const WHY_FAILED: &str = "kinds.cert.why_failed";
    /// "Certificat".
    pub const WHY_CERTIFICATE: &str = "kinds.cert.why_certificate";
    /// While the tables of the chain are read.
    pub const CHAIN_LOADING: &str = "kinds.cert.chain_loading";
    /// The Certificate owns no CertificateRequest.
    pub const CHAIN_NONE: &str = "kinds.cert.chain_none";
    /// The request owns no Order (not ACME, or not created yet).
    pub const CHAIN_NO_ORDER: &str = "kinds.cert.chain_no_order";
    /// "Le cluster ne sert pas {resource}.".
    pub const CHAIN_UNAVAILABLE: &str = "kinds.cert.chain_unavailable";
    /// "kubectl auth can-i {verb} {resource} -n {namespace}".
    pub const CHAIN_FORBIDDEN_COMMAND: &str = "kinds.cert.chain_forbidden_command";
    /// "il y a {duration}".
    pub const CHAIN_AGO: &str = "kinds.cert.chain_ago";
    /// "commande ACME": the edge from the request to its Order.
    pub const CHAIN_EDGE_ORDER: &str = "kinds.cert.chain_edge_order";
    /// "défi de validation": the edge from the Order to a Challenge.
    pub const CHAIN_EDGE_CHALLENGES: &str = "kinds.cert.chain_edge_challenges";
    /// "+{count} Challenge non affiché" (counted).
    pub const CHAIN_MORE_CHALLENGES: &str = "kinds.cert.chain_more_challenges";
    /// "{count} demande plus ancienne" (counted).
    pub const CHAIN_OLDER: &str = "kinds.cert.chain_older";
}

/// Every key of this file.
pub const KEYS: &[&str] = &[
    "kinds.label.cert-manager.io.certificates",
    "kinds.label.cert-manager.io.certificaterequests",
    "kinds.label.cert-manager.io.issuers",
    "kinds.label.cert-manager.io.clusterissuers",
    "kinds.label.acme.cert-manager.io.orders",
    "kinds.label.acme.cert-manager.io.challenges",
    "kinds.field.cert_ready",
    "kinds.field.cert_ready_message",
    "kinds.field.cert_issuing",
    "kinds.field.cert_failed_attempts",
    "kinds.field.cert_last_failure",
    "kinds.field.cert_secret",
    "kinds.field.cert_issuer",
    "kinds.field.cert_common_name",
    "kinds.field.cert_dns_names",
    "kinds.field.cert_not_before",
    "kinds.field.cert_not_after",
    "kinds.field.cert_renewal",
    "kinds.field.cert_revision",
    "kinds.field.cert_issuer_type",
    "kinds.field.cert_issuer_server",
    keys::TITLE,
    keys::READY_TRUE,
    keys::READY_FALSE,
    keys::READY_UNKNOWN,
    keys::EXPIRY_NONE,
    keys::WHY_LOADING,
    keys::WHY_FINE,
    keys::EXPIRES_IN,
    keys::EXPIRED_SINCE,
    keys::RENEWAL_LATE,
    "kinds.cert.why_failed.one",
    "kinds.cert.why_failed.other",
    keys::WHY_CERTIFICATE,
    keys::CHAIN_LOADING,
    keys::CHAIN_NONE,
    keys::CHAIN_NO_ORDER,
    keys::CHAIN_UNAVAILABLE,
    keys::CHAIN_FORBIDDEN_COMMAND,
    keys::CHAIN_AGO,
    keys::CHAIN_EDGE_ORDER,
    keys::CHAIN_EDGE_CHALLENGES,
    "kinds.cert.chain_more_challenges.one",
    "kinds.cert.chain_more_challenges.other",
    "kinds.cert.chain_older.one",
    "kinds.cert.chain_older.other",
];
