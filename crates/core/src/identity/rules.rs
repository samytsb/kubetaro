//! SelfSubjectRulesReview: what the rules of one namespace say we may do.
//!
//! The answer is a hint only. A real 403 is the truth, and a review with
//! `incomplete: true` (webhook authorizers: GKE IAM, Azure RBAC on AKS) never denies on
//! its own: a missing rule is [`Allowance::Unknown`], to confirm with a real list.

use kd_api::Code;
use kd_api::Params;
use kd_api::codes::param;
use serde::Deserialize;

use super::IdentityError;
use super::http_json::{Reply, decode, exchange, post_json};
use crate::live::{ApiTransport, HasCode, params_of};

/// The collection path of SelfSubjectRulesReview.
pub const SELF_SUBJECT_RULES_REVIEW_PATH: &str =
    "/apis/authorization.k8s.io/v1/selfsubjectrulesreviews";

/// The wildcard of RBAC rules (`*`).
const ALL: &str = "*";

/// One rule of a SelfSubjectRulesReview.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceRule {
    /// Verbs (`get`, `list`, `watch`, `*`).
    #[serde(default)]
    pub verbs: Vec<String>,
    /// API groups (`""`, `external-secrets.io`, `*`).
    #[serde(default)]
    pub api_groups: Vec<String>,
    /// Resources (`secrets`, `pods/log`, `*`, `*/scale`).
    #[serde(default)]
    pub resources: Vec<String>,
    /// Restricted names; empty means every name.
    #[serde(default)]
    pub resource_names: Vec<String>,
}

impl ResourceRule {
    /// Whether this rule allows `verb` on `group`/`resource` for every name.
    ///
    /// `resource` may name a subresource (`pods/log`); the matching follows the
    /// Kubernetes RBAC authorizer (`*`, the exact resource, or `*/<subresource>`).
    pub fn allows(&self, verb: &str, group: &str, resource: &str) -> bool {
        self.resource_names.is_empty() && self.matches_access(verb, group, resource)
    }

    /// Whether this rule allows `verb` on the one object `name` of `group`/`resource`
    /// (a targeted GET): the rule must not restrict names, or must list `name`.
    pub fn allows_name(&self, verb: &str, group: &str, resource: &str, name: &str) -> bool {
        (self.resource_names.is_empty() || self.resource_names.iter().any(|item| item == name))
            && self.matches_access(verb, group, resource)
    }

    /// Whether verb, group and resource match, whatever the names.
    fn matches_access(&self, verb: &str, group: &str, resource: &str) -> bool {
        matches_any(&self.verbs, verb)
            && matches_any(&self.api_groups, group)
            && self.matches_resource(resource)
    }

    fn matches_resource(&self, resource: &str) -> bool {
        let subresource = resource.split_once('/').map(|(_, sub)| sub);
        self.resources.iter().any(|rule| {
            rule == ALL
                || rule == resource
                || subresource.is_some_and(|sub| rule.strip_prefix("*/") == Some(sub))
        })
    }
}

/// Whether `values` holds `value` or the wildcard.
fn matches_any(values: &[String], value: &str) -> bool {
    values.iter().any(|item| item == ALL || item == value)
}

/// The rules of one namespace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RulesReview {
    /// The namespace reviewed.
    pub namespace: String,
    /// `status.incomplete`.
    pub incomplete: bool,
    /// `status.resourceRules`.
    pub resource_rules: Vec<ResourceRule>,
}

/// What the rules say about one access.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Allowance {
    /// A rule allows it (for every name, or for the one name asked).
    Allowed,
    /// No rule allows it and the review is complete.
    Denied,
    /// No rule allows it but the review is incomplete: confirm with a real request.
    Unknown,
}

impl RulesReview {
    /// Whether `verb` on `group`/`resource` is allowed for every name (a list or a
    /// watch).
    pub fn allows(&self, verb: &str, group: &str, resource: &str) -> Allowance {
        self.answer(|rule| rule.allows(verb, group, resource))
    }

    /// Whether `verb` on the one object `name` of `group`/`resource` is allowed (a
    /// targeted GET): a rule restricted to `resourceNames` that lists `name`
    /// allows it.
    pub fn allows_name(&self, verb: &str, group: &str, resource: &str, name: &str) -> Allowance {
        self.answer(|rule| rule.allows_name(verb, group, resource, name))
    }

    /// Allowed when one rule passes `test`, else unknown when the review is incomplete,
    /// else denied.
    fn answer(&self, test: impl Fn(&ResourceRule) -> bool) -> Allowance {
        if self.resource_rules.iter().any(test) {
            Allowance::Allowed
        } else if self.incomplete {
            Allowance::Unknown
        } else {
            Allowance::Denied
        }
    }

    /// Whether every verb of `verbs` is allowed (for example `["list", "watch"]`):
    /// allowed when each is, else unknown when the review is incomplete, else denied.
    pub fn allows_all(&self, verbs: &[&str], group: &str, resource: &str) -> Allowance {
        let mut result = Allowance::Allowed;
        for verb in verbs {
            match self.allows(verb, group, resource) {
                Allowance::Allowed => {}
                Allowance::Denied => return Allowance::Denied,
                Allowance::Unknown => result = Allowance::Unknown,
            }
        }
        result
    }

    /// The `rbac.rules_incomplete` notice, when the review is incomplete.
    pub fn incomplete_notice(&self) -> Option<RulesIncomplete> {
        self.incomplete.then(|| RulesIncomplete {
            namespace: self.namespace.clone(),
        })
    }
}

/// The notice "rights partly known: the server did not list everything"
/// (`rbac.rules_incomplete`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RulesIncomplete {
    /// The namespace reviewed.
    pub namespace: String,
}

impl HasCode for RulesIncomplete {
    fn code(&self) -> Code {
        Code::RbacRulesIncomplete
    }

    fn params(&self) -> Params {
        params_of([(param::NAMESPACE, Some(self.namespace.clone()))])
    }
}

/// Reviews the rules of `namespace`.
///
/// A 404 (the API is not served) and any other refusal are [`IdentityError::Status`]:
/// without a review, every type is to be confirmed by a real list.
pub async fn self_subject_rules_review(
    transport: &dyn ApiTransport,
    namespace: &str,
) -> Result<RulesReview, IdentityError> {
    let body = serde_json::json!({
        "apiVersion": "authorization.k8s.io/v1",
        "kind": "SelfSubjectRulesReview",
        "spec": { "namespace": namespace },
    });
    let request = post_json(SELF_SUBJECT_RULES_REVIEW_PATH, &body)?;
    match exchange(transport, request).await? {
        Reply::NotFound => Err(IdentityError::Status {
            code: Code::WatchError,
            http_status: 404,
        }),
        Reply::Body(body) => parse_rules_review(&body, namespace),
    }
}

/// Parses a SelfSubjectRulesReview answer for `namespace`.
pub fn parse_rules_review(body: &[u8], namespace: &str) -> Result<RulesReview, IdentityError> {
    let review: RulesReviewWire = decode(body)?;
    if review
        .kind
        .as_deref()
        .is_some_and(|kind| kind != "SelfSubjectRulesReview")
    {
        return Err(IdentityError::InvalidResponse);
    }
    let status = review.status.ok_or(IdentityError::InvalidResponse)?;
    if status.evaluation_error.is_some() {
        tracing::debug!(
            namespace,
            "SelfSubjectRulesReview reports an evaluation error"
        );
    }
    Ok(RulesReview {
        namespace: namespace.to_string(),
        // An evaluation error means some rules are missing, even if the server forgot
        // to say `incomplete`.
        incomplete: status.incomplete || status.evaluation_error.is_some(),
        resource_rules: status.resource_rules.unwrap_or_default(),
    })
}

/// The part of a SelfSubjectRulesReview that is read (`nonResourceRules` is skipped).
#[derive(Deserialize)]
struct RulesReviewWire {
    kind: Option<String>,
    status: Option<RulesStatusWire>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RulesStatusWire {
    resource_rules: Option<Vec<ResourceRule>>,
    #[serde(default)]
    incomplete: bool,
    /// Only its presence is used; the text (authorizer output) is never kept.
    evaluation_error: Option<serde::de::IgnoredAny>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(verbs: &[&str], groups: &[&str], resources: &[&str]) -> ResourceRule {
        let owned = |items: &[&str]| items.iter().map(|item| item.to_string()).collect();
        ResourceRule {
            verbs: owned(verbs),
            api_groups: owned(groups),
            resources: owned(resources),
            resource_names: Vec::new(),
        }
    }

    #[test]
    fn wildcards_and_subresources_match_like_rbac() {
        let all = rule(&["*"], &["*"], &["*"]);
        assert!(all.allows("list", "external-secrets.io", "externalsecrets"));
        let scale = rule(&["get"], &["apps"], &["*/scale"]);
        assert!(scale.allows("get", "apps", "deployments/scale"));
        assert!(!scale.allows("get", "apps", "deployments"));
        let logs = rule(&["get"], &[""], &["pods/log"]);
        assert!(logs.allows("get", "", "pods/log"));
        assert!(!logs.allows("get", "", "pods"));
        let core = rule(&["list"], &[""], &["secrets"]);
        assert!(!core.allows("list", "external-secrets.io", "secrets"));
        assert!(!core.allows("watch", "", "secrets"));
    }

    #[test]
    fn named_rules_do_not_allow_every_name() {
        let mut named = rule(&["get"], &[""], &["secrets"]);
        named.resource_names = vec!["payments-db".to_string()];
        assert!(!named.allows("get", "", "secrets"));
        assert!(named.allows_name("get", "", "secrets", "payments-db"));
        assert!(!named.allows_name("get", "", "secrets", "other"));
        assert!(!named.allows_name("list", "", "secrets", "payments-db"));
        let every_name = rule(&["get"], &[""], &["secrets"]);
        assert!(every_name.allows_name("get", "", "secrets", "anything"));
    }

    #[test]
    fn an_incomplete_review_never_denies_a_name() {
        let review = RulesReview {
            namespace: "payments".to_string(),
            incomplete: true,
            resource_rules: Vec::new(),
        };
        assert_eq!(
            review.allows_name("get", "", "secrets", "payments-db"),
            Allowance::Unknown
        );
    }

    #[test]
    fn an_evaluation_error_makes_the_review_incomplete() {
        let body = br#"{"kind":"SelfSubjectRulesReview","status":{"resourceRules":null,"incomplete":false,"evaluationError":"kd-witness"}}"#;
        let Ok(review) = parse_rules_review(body, "payments") else {
            panic!("valid review");
        };
        assert!(review.incomplete);
        assert_eq!(review.allows("list", "", "pods"), Allowance::Unknown);
        assert!(!format!("{review:?}").contains("kd-witness"));
    }

    #[test]
    fn allows_all_needs_every_verb() {
        let review = RulesReview {
            namespace: "payments".to_string(),
            incomplete: false,
            resource_rules: vec![rule(&["list"], &[""], &["pods"])],
        };
        assert_eq!(review.allows_all(&["list"], "", "pods"), Allowance::Allowed);
        assert_eq!(
            review.allows_all(&["list", "watch"], "", "pods"),
            Allowance::Denied
        );
        let incomplete = RulesReview {
            incomplete: true,
            ..review
        };
        assert_eq!(
            incomplete.allows_all(&["list", "watch"], "", "pods"),
            Allowance::Unknown
        );
        assert_eq!(
            incomplete.incomplete_notice().map(|notice| notice.code()),
            Some(Code::RbacRulesIncomplete)
        );
    }
}
