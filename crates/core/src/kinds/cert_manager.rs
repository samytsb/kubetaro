//! cert-manager (groups `cert-manager.io` and `acme.cert-manager.io`): the hooks of its
//! kinds in the generic browser, read by the "Why?" of a Certificate in the UI too.
//!
//! - Certificates: the severity of a row comes from the `Ready` column the CRD prints
//!   and from the time left (expired or under 7 days fails, under 30 days warns);
//!   the CRD prints no expiry, so `status.notAfter` and `status.renewalTime` are read
//!   from the full object as two more columns (`Expires`, `Renews`,
//!   [`super::StatusColumn`]). The "Résumé" (and the Why tab of the detail of a
//!   Certificate) reads the conditions `Ready` and `Issuing`, the failed
//!   issuances, the Secret, the issuer, the names and the validity.
//! - CertificateRequests, Issuers and ClusterIssuers: the severity from `Ready` (and
//!   `Denied` of a request); an issuer says its type and server.
//! - Orders and Challenges (ACME): the severity from their `State`.
//! - The issuance chain of a Certificate ([`issuance_chain`]): its newest
//!   CertificateRequest, the Order that request owns and the Challenges of that Order,
//!   linked by owner uid in the rows of their tables (metadata and printer columns: no
//!   CSR, no certificate, no challenge key is ever read).
//!
//! Like Argo CD, cert-manager is not a group of Kubernetes itself: its kinds go to
//! "Ressources personnalisées" with these hooks ([`super::enricher_for`]), and a
//! cluster without cert-manager never lists them.

use kd_api::overview::certificate_fails;
use kd_api::resources::cert_manager::{ChallengeStep, OrderStep, RequestStep};
use kd_api::resources::{
    CellValue, ColumnDef, ColumnType, GenericRow, KindCategory, ResourceKind, SummaryField,
};
use kd_api::rows::Severity;
use kd_api::view::{ListView, ViewMarks};
use serde_json::Value;

use super::workloads::format_time;
use super::{KindEnricher, KindRef, RowCells, StatusColumn, field, text_at, value_at};
use crate::model::text::{clean_address, clean_message};

pub use kd_api::resources::cert_manager::{
    ACME_GROUP, CERTIFICATE_REQUESTS, CERTIFICATES, CHALLENGES, ChainRead, GROUP, IssuanceChain,
    MAX_CHALLENGES, ORDERS, SOON_MILLIS, URGENT_MILLIS, columns, fields,
};

/// The kinds of cert-manager, in sidebar order.
pub const KINDS: &[KindRef] = &[
    KindRef::namespaced(GROUP, "v1", CERTIFICATES, "Certificate"),
    KindRef::namespaced(GROUP, "v1", CERTIFICATE_REQUESTS, "CertificateRequest"),
    KindRef::namespaced(GROUP, "v1", "issuers", "Issuer"),
    KindRef::cluster(GROUP, "v1", "clusterissuers", "ClusterIssuer"),
    KindRef::namespaced(ACME_GROUP, "v1", ORDERS, "Order"),
    KindRef::namespaced(ACME_GROUP, "v1", CHALLENGES, "Challenge"),
];

/// The columns of Certificates read from `status`.
pub(crate) const CERTIFICATE_STATUS_COLUMNS: &[StatusColumn] = &[
    StatusColumn {
        name: columns::EXPIRES,
        column_type: ColumnType::Date,
        path: &["notAfter"],
        priority: 0,
        cell: None,
    },
    StatusColumn {
        name: columns::RENEWS,
        column_type: ColumnType::Date,
        path: &["renewalTime"],
        priority: 1,
        cell: None,
    },
];

/// The columns of Certificates shown by default.
const CERTIFICATE_COLUMNS: &[&str] = &[
    "Name",
    columns::READY,
    columns::SECRET,
    columns::ISSUER,
    columns::EXPIRES,
    columns::RENEWS,
    "Age",
];

/// Most DNS names written in the summary of a Certificate.
pub const MAX_DNS_NAMES: usize = 10;

/// The hooks of the cert-manager kinds.
#[derive(Debug, Clone, Copy, Default)]
pub struct CertManagerKinds;

impl KindEnricher for CertManagerKinds {
    fn views(&self, kind: &ResourceKind) -> &'static [ListView] {
        match kind.plural.as_str() {
            CERTIFICATES => &[ListView::NotReady, ListView::Expiring],
            // An issuer is ready or fails (`ready_severity`): it never warns.
            "issuers" | "clusterissuers" => super::FAILING,
            CERTIFICATE_REQUESTS => super::FAILING_WARNING,
            ORDERS | CHALLENGES => super::FAILING,
            _ => &[],
        }
    }

    fn view_marks(&self, kind: &ResourceKind, row: RowCells<'_>, severity: Severity) -> ViewMarks {
        if kind.plural != CERTIFICATES {
            return super::severity_marks(severity);
        }
        // As the severity: read when the row arrives, not again as time passes.
        let expiring = match (row.date(columns::EXPIRES), row.now) {
            (Some(expires), Some(now)) => expires - now < URGENT_MILLIS,
            _ => false,
        };
        ViewMarks::NONE
            .with_if(ListView::NotReady, row.text(columns::READY) != Some("True"))
            .with_if(ListView::Expiring, expiring)
    }

    fn category(&self) -> KindCategory {
        KindCategory::Custom
    }

    fn kinds(&self) -> &'static [KindRef] {
        KINDS
    }

    fn severity(&self, kind: &ResourceKind, row: RowCells<'_>) -> Severity {
        match kind.plural.as_str() {
            CERTIFICATES => certificate_severity(
                row.text(columns::READY),
                row.date(columns::EXPIRES),
                row.now,
            ),
            "issuers" | "clusterissuers" => ready_severity(row.text(columns::READY)),
            CERTIFICATE_REQUESTS => {
                if row.text(columns::DENIED) == Some("True") {
                    Severity::Failing
                } else {
                    match row.text(columns::READY) {
                        Some("True") => Severity::Healthy,
                        Some("False") => Severity::Warning,
                        _ => Severity::Unknown,
                    }
                }
            }
            ORDERS | CHALLENGES => acme_severity(row.text(columns::STATE)),
            _ => Severity::Unknown,
        }
    }

    fn summary_fields(&self, kind: &ResourceKind, object: &Value) -> Vec<SummaryField> {
        match kind.plural.as_str() {
            CERTIFICATES => certificate_fields(object),
            "issuers" | "clusterissuers" => issuer_fields(object),
            _ => Vec::new(),
        }
    }

    fn preferred_columns(&self, kind: &ResourceKind) -> Option<&'static [&'static str]> {
        (kind.plural == CERTIFICATES).then_some(CERTIFICATE_COLUMNS)
    }

    fn status_columns(&self, kind: &ResourceKind) -> &'static [StatusColumn] {
        if kind.group == GROUP && kind.plural == CERTIFICATES {
            CERTIFICATE_STATUS_COLUMNS
        } else {
            &[]
        }
    }
}

/// The severity of a `Ready` status: `True` is fine, `False` fails.
pub fn ready_severity(ready: Option<&str>) -> Severity {
    match ready {
        Some("True") => Severity::Healthy,
        Some("False") => Severity::Failing,
        _ => Severity::Unknown,
    }
}

/// The severity of a Certificate: one that fails ([`certificate_fails`]) or is under 7 days does;
/// under 30 days needs attention; ready is fine.
pub fn certificate_severity(
    ready: Option<&str>,
    expires: Option<kd_api::UnixMillis>,
    now: Option<kd_api::UnixMillis>,
) -> Severity {
    let left = expires.zip(now).map(|(expires, now)| expires - now);
    if certificate_fails(ready, left) {
        return Severity::Failing;
    }
    match left {
        Some(left) if left < URGENT_MILLIS => Severity::Failing,
        Some(left) if left < SOON_MILLIS => Severity::Warning,
        _ => Severity::Healthy,
    }
}

/// The severity of the `State` of an ACME order or challenge.
fn acme_severity(state: Option<&str>) -> Severity {
    match state {
        Some("valid") => Severity::Healthy,
        Some("pending" | "ready" | "processing") => Severity::Progressing,
        Some("invalid" | "errored" | "expired") => Severity::Failing,
        _ => Severity::Unknown,
    }
}

/// The condition of a type in `status.conditions`.
fn condition<'a>(object: &'a Value, kind: &str) -> Option<&'a Value> {
    value_at(object, &["status", "conditions"])?
        .as_array()?
        .iter()
        .find(|condition| text_at(condition, &["type"]) == Some(kind))
}

/// `True`, or `False (Expired)` with the reason of a status that is not `True`.
fn ready_text(object: &Value) -> Option<String> {
    let ready = condition(object, "Ready")?;
    let status = text_at(ready, &["status"])?;
    Some(match text_at(ready, &["reason"]) {
        Some(reason) if status != "True" && !reason.is_empty() => format!("{status} ({reason})"),
        _ => status.to_string(),
    })
}

/// The summary lines of a Certificate, from its full object (sanitized).
fn certificate_fields(object: &Value) -> Vec<SummaryField> {
    let mut lines = Vec::new();
    let mut push = |label: &str, value: Option<String>| {
        if let Some(value) = value.filter(|value| !value.trim().is_empty()) {
            lines.push(field(label, value));
        }
    };
    push(fields::READY, ready_text(object));
    let ready = condition(object, "Ready");
    push(
        fields::READY_MESSAGE,
        ready
            .and_then(|ready| text_at(ready, &["message"]))
            .map(clean_message),
    );
    // `Issuing` is there while an issuance runs, or waits to be retried after a failure.
    let issuing = condition(object, "Issuing")
        .filter(|issuing| text_at(issuing, &["status"]) == Some("True"));
    push(
        fields::ISSUING,
        issuing.and_then(|issuing| {
            let message = clean_message(text_at(issuing, &["message"])?);
            Some(match text_at(issuing, &["reason"]) {
                Some(reason) if !reason.is_empty() => format!("{reason} : {message}"),
                _ => message,
            })
        }),
    );
    push(
        fields::FAILED_ATTEMPTS,
        value_at(object, &["status", "failedIssuanceAttempts"])
            .and_then(Value::as_u64)
            .filter(|count| *count > 0)
            .map(|count| count.to_string()),
    );
    push(
        fields::LAST_FAILURE,
        text_at(object, &["status", "lastFailureTime"]).map(format_time),
    );
    push(
        fields::SECRET,
        text_at(object, &["spec", "secretName"]).map(str::to_string),
    );
    push(fields::ISSUER, issuer_ref(object));
    push(
        fields::COMMON_NAME,
        text_at(object, &["spec", "commonName"]).map(str::to_string),
    );
    push(fields::DNS_NAMES, dns_names(object));
    for (label, path) in [
        (fields::NOT_BEFORE, "notBefore"),
        (fields::NOT_AFTER, "notAfter"),
        (fields::RENEWAL, "renewalTime"),
    ] {
        push(label, text_at(object, &["status", path]).map(format_time));
    }
    push(
        fields::REVISION,
        value_at(object, &["status", "revision"])
            .and_then(Value::as_u64)
            .map(|revision| revision.to_string()),
    );
    lines
}

/// `ClusterIssuer letsencrypt-prod`: the kind (an `Issuer` by default) and the name of
/// the issuer of a Certificate.
fn issuer_ref(object: &Value) -> Option<String> {
    let name = text_at(object, &["spec", "issuerRef", "name"])?;
    let kind = text_at(object, &["spec", "issuerRef", "kind"]).unwrap_or("Issuer");
    Some(format!("{kind} {name}"))
}

/// `api.example.com, www.example.com (+3)`: the DNS names, the first ten.
fn dns_names(object: &Value) -> Option<String> {
    let names: Vec<&str> = value_at(object, &["spec", "dnsNames"])?
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    if names.is_empty() {
        return None;
    }
    let mut text = names
        .iter()
        .take(MAX_DNS_NAMES)
        .copied()
        .collect::<Vec<_>>()
        .join(", ");
    if names.len() > MAX_DNS_NAMES {
        text.push_str(&format!(" (+{})", names.len() - MAX_DNS_NAMES));
    }
    Some(text)
}

/// The summary lines of an Issuer or ClusterIssuer: ready, its message, its type and
/// server (never the ACME account email).
fn issuer_fields(object: &Value) -> Vec<SummaryField> {
    let mut lines = Vec::new();
    let mut push = |label: &str, value: Option<String>| {
        if let Some(value) = value.filter(|value| !value.trim().is_empty()) {
            lines.push(field(label, value));
        }
    };
    push(fields::READY, ready_text(object));
    push(
        fields::READY_MESSAGE,
        condition(object, "Ready")
            .and_then(|ready| text_at(ready, &["message"]))
            .map(clean_message),
    );
    let types = [
        ("acme", "ACME"),
        ("ca", "CA"),
        ("vault", "Vault"),
        ("selfSigned", "SelfSigned"),
        ("venafi", "Venafi"),
    ];
    let kind = types
        .iter()
        .find(|(key, _)| value_at(object, &["spec", key]).is_some());
    push(
        fields::ISSUER_TYPE,
        kind.map(|(_, name)| (*name).to_string()),
    );
    push(
        fields::ISSUER_SERVER,
        text_at(object, &["spec", "acme", "server"])
            .or_else(|| text_at(object, &["spec", "vault", "server"]))
            .map(clean_address),
    );
    lines
}

/// One table the issuance chain reads: how its list went, its columns, and its rows (a
/// whole namespace: [`issuance_chain`] keeps those of the owner).
#[derive(Debug, Clone)]
pub struct ChainRows<'a> {
    /// How the table was read.
    pub read: ChainRead,
    /// Its columns.
    pub columns: &'a [ColumnDef],
    /// Its rows.
    pub rows: Vec<&'a GenericRow>,
}

/// The issuance chain of the Certificate of uid `certificate`: its newest
/// CertificateRequest (newest `creationTimestamp`; `-10` before `-9` on a tie), the
/// newest Order that request owns, and the Challenges of that Order (worst first, at
/// most [`MAX_CHALLENGES`]). Links are owner uids; states and texts are the printer
/// columns of the CRDs, the messages cleaned ([`clean_message`]).
pub fn issuance_chain(
    certificate: &str,
    requests: &ChainRows<'_>,
    orders: &ChainRows<'_>,
    challenges: &ChainRows<'_>,
) -> IssuanceChain {
    let mine = owned_by(&requests.rows, certificate);
    let request = mine.first().copied();
    let order = request
        .and_then(|row| row.uid.as_deref())
        .and_then(|uid| owned_by(&orders.rows, uid).first().copied());
    let mut found = order
        .and_then(|row| row.uid.as_deref())
        .map(|uid| owned_by(&challenges.rows, uid))
        .unwrap_or_default();
    found.sort_by(|a, b| {
        b.severity
            .cmp(&a.severity)
            .then_with(|| a.key.name.cmp(&b.key.name))
    });
    let more_challenges = found.len().saturating_sub(MAX_CHALLENGES);
    found.truncate(MAX_CHALLENGES);
    let count = |count: usize| u32::try_from(count).unwrap_or(u32::MAX);
    IssuanceChain {
        requests_read: requests.read.clone(),
        request: request.map(|row| RequestStep {
            key: row.key.clone(),
            severity: row.severity,
            created_at: row.created_at,
            approved: cell_text(row, requests.columns, columns::APPROVED),
            denied: cell_text(row, requests.columns, columns::DENIED),
            ready: cell_text(row, requests.columns, columns::READY),
            message: cell_message(row, requests.columns, columns::STATUS),
        }),
        older_requests: count(mine.len().saturating_sub(1)),
        orders_read: orders.read.clone(),
        order: order.map(|row| OrderStep {
            key: row.key.clone(),
            severity: row.severity,
            created_at: row.created_at,
            state: cell_text(row, orders.columns, columns::STATE),
            reason: cell_message(row, orders.columns, columns::REASON),
        }),
        challenges_read: challenges.read.clone(),
        challenges: found
            .into_iter()
            .map(|row| ChallengeStep {
                key: row.key.clone(),
                severity: row.severity,
                domain: cell_text(row, challenges.columns, columns::DOMAIN),
                state: cell_text(row, challenges.columns, columns::STATE),
                reason: cell_message(row, challenges.columns, columns::REASON),
            })
            .collect(),
        more_challenges: count(more_challenges),
    }
}

/// The rows owned by `uid`, newest first.
fn owned_by<'a>(rows: &[&'a GenericRow], uid: &str) -> Vec<&'a GenericRow> {
    if uid.is_empty() {
        return Vec::new();
    }
    let mut owned: Vec<&GenericRow> = rows
        .iter()
        .copied()
        .filter(|row| row.owners.iter().any(|owner| owner.uid == uid))
        .collect();
    owned.sort_by(|a, b| {
        b.created_at
            .cmp(&a.created_at)
            .then_with(|| (b.key.name.len(), &b.key.name).cmp(&(a.key.name.len(), &a.key.name)))
    });
    owned
}

/// The text of a cell (a boolean as `True` or `False`); `None` when blank.
fn cell_text(row: &GenericRow, columns: &[ColumnDef], name: &str) -> Option<String> {
    match row.cell_named(columns, name)? {
        CellValue::Text(text) if !text.trim().is_empty() => Some(text.clone()),
        CellValue::Bool(true) => Some("True".to_string()),
        CellValue::Bool(false) => Some("False".to_string()),
        _ => None,
    }
}

/// A message cell, cleaned ([`clean_message`]).
fn cell_message(row: &GenericRow, columns: &[ColumnDef], name: &str) -> Option<String> {
    let text = cell_text(row, columns, name)?;
    let message = clean_message(&text);
    let message = message.trim();
    (!message.is_empty()).then(|| message.to_string())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn values(lines: &[SummaryField], label: &str) -> Vec<String> {
        lines
            .iter()
            .filter(|line| line.label == label)
            .map(|line| line.value.clone())
            .collect()
    }

    #[test]
    fn states_give_the_severity() {
        assert_eq!(ready_severity(Some("True")), Severity::Healthy);
        assert_eq!(ready_severity(Some("False")), Severity::Failing);
        assert_eq!(ready_severity(Some("Unknown")), Severity::Unknown);
        assert_eq!(ready_severity(None), Severity::Unknown);
        assert_eq!(acme_severity(Some("valid")), Severity::Healthy);
        assert_eq!(acme_severity(Some("pending")), Severity::Progressing);
        assert_eq!(acme_severity(Some("errored")), Severity::Failing);
        let now = Some(1_000 * 86_400_000);
        let left = |days: i64| now.map(|now| now + days * 86_400_000);
        assert_eq!(
            certificate_severity(Some("True"), left(60), now),
            Severity::Healthy
        );
        assert_eq!(
            certificate_severity(Some("True"), left(20), now),
            Severity::Warning
        );
        assert_eq!(
            certificate_severity(Some("True"), left(5), now),
            Severity::Failing
        );
        assert_eq!(
            certificate_severity(Some("False"), left(60), now),
            Severity::Failing
        );
        // "Problèmes" counts it too: nothing says that it is ready.
        for unknown in [Some("Unknown"), None] {
            assert_eq!(
                certificate_severity(unknown, left(60), now),
                Severity::Failing
            );
        }
        // Without a time, the `Ready` state alone.
        assert_eq!(
            certificate_severity(Some("True"), left(5), None),
            Severity::Healthy
        );
    }

    #[test]
    fn its_messages_lose_their_tokens_and_the_secrets_of_their_addresses() {
        let raw = "Post \"https://bot:witness@acme.example.com/x?a=1\": Bearer kd-witness-token";
        let clean = "Post \"https://acme.example.com/x?…\": Bearer [redacted]";
        let object = json!({"status": {"conditions": [
            {"type": "Ready", "status": "False", "message": raw},
            {"type": "Issuing", "status": "True", "reason": "Failed", "message": raw},
        ]}});
        let certificate = certificate_fields(&object);
        assert_eq!(values(&certificate, fields::READY_MESSAGE), [clean]);
        assert_eq!(
            values(&certificate, fields::ISSUING),
            [format!("Failed : {clean}")]
        );
        let issuer = issuer_fields(&object);
        assert_eq!(values(&issuer, fields::READY_MESSAGE), [clean]);
    }

    #[test]
    fn the_summary_says_why_a_certificate_is_not_ready() {
        let object = json!({
            "spec": {
                "secretName": "api-tls",
                "issuerRef": {"name": "letsencrypt-prod", "kind": "ClusterIssuer"},
                "commonName": "api.example.com",
                "dnsNames": ["api.example.com", "www.example.com"],
            },
            "status": {
                "conditions": [
                    {"type": "Ready", "status": "False", "reason": "Expired",
                        "message": "Certificate expired on Sun, 15 Nov 2026 08:00:00 UTC"},
                    {"type": "Issuing", "status": "True", "reason": "Failed",
                        "message": "The certificate request has failed to complete and will be retried"},
                ],
                "failedIssuanceAttempts": 3,
                "lastFailureTime": "2026-11-17T09:12:00Z",
                "notBefore": "2026-08-17T08:00:00Z",
                "notAfter": "2026-11-15T08:00:00Z",
                "renewalTime": "2026-10-16T08:00:00Z",
                "revision": 4,
            },
        });
        let lines = certificate_fields(&object);
        assert_eq!(values(&lines, fields::READY), ["False (Expired)"]);
        assert_eq!(
            values(&lines, fields::ISSUING),
            ["Failed : The certificate request has failed to complete and will be retried"]
        );
        assert_eq!(values(&lines, fields::FAILED_ATTEMPTS), ["3"]);
        assert_eq!(
            values(&lines, fields::LAST_FAILURE),
            ["2026-11-17 09:12:00 UTC"]
        );
        assert_eq!(
            values(&lines, fields::ISSUER),
            ["ClusterIssuer letsencrypt-prod"]
        );
        assert_eq!(
            values(&lines, fields::DNS_NAMES),
            ["api.example.com, www.example.com"]
        );
        assert_eq!(
            values(&lines, fields::NOT_AFTER),
            ["2026-11-15 08:00:00 UTC"]
        );
        assert_eq!(values(&lines, fields::REVISION), ["4"]);
    }

    #[test]
    fn a_ready_certificate_and_an_issuer_say_little() {
        let names: Vec<String> = (0..12)
            .map(|index| format!("n{index}.example.com"))
            .collect();
        let object = json!({
            "spec": {"secretName": "web-tls", "issuerRef": {"name": "internal-ca"},
                "dnsNames": names},
            "status": {"conditions": [
                {"type": "Ready", "status": "True", "reason": "Ready",
                    "message": "Certificate is up to date and has not expired"},
                {"type": "Issuing", "status": "False", "message": "done"},
            ]},
        });
        let lines = certificate_fields(&object);
        assert_eq!(values(&lines, fields::READY), ["True"]);
        assert!(values(&lines, fields::ISSUING).is_empty());
        assert!(values(&lines, fields::FAILED_ATTEMPTS).is_empty());
        assert_eq!(values(&lines, fields::ISSUER), ["Issuer internal-ca"]);
        assert!(values(&lines, fields::DNS_NAMES)[0].ends_with("(+2)"));

        let issuer = json!({
            "spec": {"acme": {"server": "https://acme-v02.api.letsencrypt.org/directory",
                "email": "someone@example.com"}},
            "status": {"conditions": [{"type": "Ready", "status": "True",
                "message": "The ACME account was registered with the ACME server"}]},
        });
        let lines = issuer_fields(&issuer);
        assert_eq!(values(&lines, fields::ISSUER_TYPE), ["ACME"]);
        assert_eq!(
            values(&lines, fields::ISSUER_SERVER),
            ["https://acme-v02.api.letsencrypt.org/directory"]
        );
        assert!(
            lines.iter().all(|line| !line.value.contains('@')),
            "no account email"
        );
    }

    #[test]
    fn the_server_of_an_issuer_is_shown_without_its_account_and_its_query() {
        for (kind, server, shown) in [
            (
                "acme",
                "https://reader:witness-password@acme.invalid/dir",
                "https://acme.invalid/dir",
            ),
            (
                "vault",
                "https://vault.invalid:8200/v1?key=witness",
                "https://vault.invalid:8200/v1?…",
            ),
            (
                "vault",
                "https://reader:wit,ne'ss@vault.invalid",
                "https://vault.invalid",
            ),
            // A password with a `?`, or a query with an `@`: nothing says which.
            (
                "vault",
                "https://reader:wit?ness@vault.invalid",
                "https://…",
            ),
            ("acme", "https://acme.invalid?key=wit@ness", "https://…"),
        ] {
            let issuer = json!({"spec": {kind: {"server": server}}});
            let lines = issuer_fields(&issuer);
            assert_eq!(values(&lines, fields::ISSUER_SERVER), [shown]);
        }
    }

    #[test]
    fn only_certificates_read_their_status() {
        let kinds = CertManagerKinds;
        let certificates = super::super::resource_kind(&KINDS[0], KindCategory::Custom);
        let issuers = super::super::resource_kind(&KINDS[2], KindCategory::Custom);
        assert_eq!(
            kinds
                .status_columns(&certificates)
                .iter()
                .map(|column| column.name)
                .collect::<Vec<_>>(),
            [columns::EXPIRES, columns::RENEWS]
        );
        assert!(kinds.status_columns(&issuers).is_empty());
        // The kinds of cert-manager get these hooks.
        let hooks = super::super::enricher_for(&certificates);
        assert_eq!(hooks.status_columns(&certificates).len(), 2);
        assert_eq!(
            hooks.preferred_columns(&certificates),
            Some(CERTIFICATE_COLUMNS)
        );
        // The kinds of the issuance chain are listed in metadata form.
        for chain_kind in [&KINDS[1], &KINDS[4], &KINDS[5]] {
            let kind = super::super::resource_kind(chain_kind, KindCategory::Custom);
            assert!(kinds.status_columns(&kind).is_empty(), "{}", kind.plural);
        }
    }

    fn column(name: &str) -> ColumnDef {
        ColumnDef {
            name: name.to_string(),
            column_type: ColumnType::String,
            format: String::new(),
            priority: 0,
        }
    }

    /// A row of a chain table: name, uid, owner uid, creation time, severity, cells.
    fn row(
        name: &str,
        uid: &str,
        owner: &str,
        created_at: i64,
        severity: Severity,
        cells: &[&str],
    ) -> GenericRow {
        GenericRow {
            key: kd_api::ObjectKey {
                kind: kd_api::Kind::Resource(kd_api::ResourceId::of(GROUP, "x")),
                namespace: Some("checkout".to_string()),
                name: name.to_string(),
            },
            uid: Some(uid.to_string()),
            resource_version: None,
            cells: cells
                .iter()
                .map(|cell| CellValue::Text((*cell).to_string()))
                .collect(),
            primary_cells: 0,
            created_at: Some(created_at),
            deleting_at: None,
            severity,
            marks: Default::default(),
            labels: Vec::new(),
            owners: vec![kd_api::resources::OwnerLink {
                kind: "Owner".to_string(),
                name: "owner".to_string(),
                uid: owner.to_string(),
                controller: true,
            }],
            volume: None,
            meters: Default::default(),
            deleted: false,
        }
    }

    /// A listed table of the chain.
    fn listed<'a>(columns: &'a [ColumnDef], rows: &'a [GenericRow]) -> ChainRows<'a> {
        ChainRows {
            read: ChainRead::Listed,
            columns,
            rows: rows.iter().collect(),
        }
    }

    #[test]
    fn the_chain_follows_the_owners_from_the_newest_request() {
        let request_columns = [
            column("Name"),
            column(columns::APPROVED),
            column(columns::DENIED),
            column(columns::READY),
            column(columns::STATUS),
        ];
        let order_columns = [
            column("Name"),
            column(columns::STATE),
            column(columns::REASON),
        ];
        let challenge_columns = [
            column("Name"),
            column(columns::STATE),
            column(columns::DOMAIN),
            column(columns::REASON),
        ];
        let failed = "Failed to wait for order\u{202E} Bearer eyJhbGciOiJIUzI1NiJ9.e30.x";
        let requests = [
            row(
                "web-tls-3",
                "cr-3",
                "cert",
                100,
                Severity::Healthy,
                &["web-tls-3", "True", "", "True", "Certificate fetched"],
            ),
            row(
                "web-tls-4",
                "cr-4",
                "cert",
                200,
                Severity::Warning,
                &["web-tls-4", "True", "", "False", failed],
            ),
            row(
                "other-tls-1",
                "cr-x",
                "other",
                300,
                Severity::Healthy,
                &["other-tls-1", "True", "", "True", ""],
            ),
        ];
        let orders = [
            row(
                "web-tls-3-1",
                "o-3",
                "cr-3",
                101,
                Severity::Healthy,
                &["web-tls-3-1", "valid", ""],
            ),
            row(
                "web-tls-4-1",
                "o-4",
                "cr-4",
                201,
                Severity::Failing,
                &["web-tls-4-1", "invalid", "order is invalid"],
            ),
        ];
        let challenges = [
            row(
                "web-tls-4-1-a",
                "ch-a",
                "o-4",
                202,
                Severity::Healthy,
                &["web-tls-4-1-a", "valid", "www.example.com", ""],
            ),
            row(
                "web-tls-4-1-b",
                "ch-b",
                "o-4",
                202,
                Severity::Failing,
                &["web-tls-4-1-b", "invalid", "shop.example.com", "404"],
            ),
            row(
                "web-tls-3-1-a",
                "ch-c",
                "o-3",
                102,
                Severity::Healthy,
                &["web-tls-3-1-a", "valid", "old.example.com", ""],
            ),
        ];
        let chain = issuance_chain(
            "cert",
            &listed(&request_columns, &requests),
            &listed(&order_columns, &orders),
            &listed(&challenge_columns, &challenges),
        );
        let request = chain.request.as_ref().expect("a request");
        assert_eq!(request.key.name, "web-tls-4");
        assert_eq!(request.ready.as_deref(), Some("False"));
        assert_eq!(request.approved.as_deref(), Some("True"));
        assert_eq!(request.denied, None, "a blank cell is none");
        let message = request.message.as_deref().unwrap_or_default();
        assert!(message.starts_with("Failed to wait for order"), "{message}");
        assert!(
            !message.contains('\u{202E}') && !message.contains("eyJ"),
            "{message}"
        );
        assert_eq!(
            chain.older_requests, 1,
            "the other Certificate's request is not counted"
        );
        let order = chain.order.as_ref().expect("an order");
        assert_eq!(order.key.name, "web-tls-4-1");
        assert_eq!(order.state.as_deref(), Some("invalid"));
        assert_eq!(
            chain
                .challenges
                .iter()
                .map(|step| step.domain.as_deref().unwrap_or_default())
                .collect::<Vec<_>>(),
            ["shop.example.com", "www.example.com"],
            "the challenges of the newest order, failing first"
        );
        assert_eq!(chain.worst(), Severity::Failing);
        // A refused list is said, and what is below it stays empty; an empty uid links
        // nothing.
        let refused = ChainRows {
            read: ChainRead::Forbidden {
                verb: "list".to_string(),
                resource: "orders.acme.cert-manager.io".to_string(),
            },
            columns: &[],
            rows: Vec::new(),
        };
        let chain = issuance_chain(
            "cert",
            &listed(&request_columns, &requests),
            &refused,
            &refused,
        );
        assert!(chain.request.is_some() && chain.order.is_none());
        assert!(matches!(chain.orders_read, ChainRead::Forbidden { .. }));
        let none = issuance_chain("", &listed(&request_columns, &requests), &refused, &refused);
        assert!(none.request.is_none() && none.older_requests == 0);
    }

    #[test]
    fn many_challenges_are_counted() {
        let challenge_columns = [
            column("Name"),
            column(columns::STATE),
            column(columns::DOMAIN),
        ];
        let requests = [row("a-1", "cr", "cert", 1, Severity::Warning, &["a-1"])];
        let orders = [row(
            "a-1-1",
            "o",
            "cr",
            2,
            Severity::Progressing,
            &["a-1-1"],
        )];
        let challenges: Vec<GenericRow> = (0..15)
            .map(|index| {
                let name = format!("a-1-1-{index:02}");
                row(
                    &name,
                    &name,
                    "o",
                    3,
                    Severity::Progressing,
                    &[&name, "pending", "x.example.com"],
                )
            })
            .collect();
        let chain = issuance_chain(
            "cert",
            &listed(&[], &requests),
            &listed(&[], &orders),
            &listed(&challenge_columns, &challenges),
        );
        assert_eq!(chain.challenges.len(), MAX_CHALLENGES);
        assert_eq!(chain.more_challenges, 5);
        assert_eq!(chain.challenges[0].state.as_deref(), Some("pending"));
        assert_eq!(
            chain.request.as_ref().and_then(|step| step.ready.clone()),
            None
        );
    }
}
