//! What the app does with permissions.
//!
//! - [`TypeAccess`]: whether a type is readable, from the rules review hint and the real
//!   requests. A real answer always wins over the hint. The hint of a list or watch is
//!   [`list_watch_hint`]; the hint of a targeted GET of one named object is
//!   [`targeted_get_hint`], which honours rules restricted to `resourceNames`.
//! - [`plan_namespaces`]: when a cluster-wide list or watch is refused, the app watches
//!   namespace by namespace: the context namespace first, then the configured list,
//!   then the other known namespaces, up to the cap ([`DEFAULT_NAMESPACE_CAP`],
//!   configurable). Namespaces past the cap are "non suivi" (untracked), never
//!   "absent" and never a lack of rights.
//! - [`Refusal`]: the `rbac.forbidden` message (verb, resource, namespace, user) and
//!   its copyable `kubectl auth can-i` command ([`CanICheck`], `fix.check_can_i`).

use kd_api::codes::param;
use kd_api::text::shell_word;
use kd_api::{Code, Kind, Params};

use super::review::ConfirmedIdentity;
use super::rules::{Allowance, RulesReview};
use crate::live::{HasCode, ResourceSpec, params_of};

/// The default cap of namespaces watched one by one (50, configurable).
pub const DEFAULT_NAMESPACE_CAP: usize = 50;

/// The longest namespace name (a DNS label).
const MAX_NAMESPACE_LEN: usize = 63;

/// What a real request answered for a type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ObservedAccess {
    /// A list (or watch) succeeded.
    Listed,
    /// A list (or watch) was refused with 403.
    Forbidden,
}

/// Whether the app may show a type as readable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TypeAccess {
    /// Readable: a list succeeded, or the rules allow it.
    Readable,
    /// "non lisible : droits insuffisants": a real 403, or a complete review denies it.
    Unreadable,
    /// Not known yet: no review, or an incomplete one. The type is not greyed out until
    /// a real list answers.
    Confirming,
}

impl TypeAccess {
    /// Combines the rules review `hint` with the `observed` answer of a real request:
    /// the real answer always wins (a 403 is the truth; a success too).
    ///
    /// The hint never stops the real request: the app lists every type anyway, and
    /// calls this again with its answer.
    pub fn from_evidence(hint: Option<Allowance>, observed: Option<ObservedAccess>) -> TypeAccess {
        match (observed, hint) {
            (Some(ObservedAccess::Listed), _) => TypeAccess::Readable,
            (Some(ObservedAccess::Forbidden), _) => TypeAccess::Unreadable,
            (None, Some(Allowance::Allowed)) => TypeAccess::Readable,
            (None, Some(Allowance::Denied)) => TypeAccess::Unreadable,
            (None, Some(Allowance::Unknown) | None) => TypeAccess::Confirming,
        }
    }
}

/// The rules review hint for a list and a watch of the resource of `spec` (every name).
pub fn list_watch_hint(review: &RulesReview, spec: &ResourceSpec) -> Allowance {
    review.allows_all(&["list", "watch"], &spec.group, &spec.plural)
}

/// The rules review hint for a targeted GET of the object `name` of `spec` (for example
/// the metadata of the Secret `payments-db`): a rule such as `get secrets [payments-db]`
/// allows it.
pub fn targeted_get_hint(review: &RulesReview, spec: &ResourceSpec, name: &str) -> Allowance {
    review.allows_name("get", &spec.group, &spec.plural, name)
}

/// Whether one namespace is watched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NamespaceTracking {
    /// A per-namespace watch runs for it.
    Tracked,
    /// "non suivi": past the cap, or not among the candidates. Never shown as absent.
    Untracked,
}

/// The namespaces watched one by one after a cluster-wide refusal.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NamespacePlan {
    tracked: Vec<String>,
    untracked: Vec<String>,
}

/// Plans the per-namespace watches of a type whose cluster-wide list or watch was
/// refused.
///
/// Candidates, in priority order, without duplicates: `context_namespace` (the
/// `namespace` of the kubeconfig context), then `configured` (the settings list, in its
/// order), then `discovered` (other known namespaces, for example those that hold
/// ExternalSecrets, sorted by name). Names that are not valid namespace names are
/// dropped. The first `cap` candidates are tracked (a cap of 0 counts as 1, so that the
/// context namespace is always watched); the rest are untracked.
pub fn plan_namespaces(
    context_namespace: Option<&str>,
    configured: &[String],
    discovered: &[String],
    cap: usize,
) -> NamespacePlan {
    let mut sorted_discovered: Vec<&str> = discovered.iter().map(String::as_str).collect();
    sorted_discovered.sort_unstable();
    let mut candidates: Vec<String> = Vec::new();
    let all = context_namespace
        .into_iter()
        .chain(configured.iter().map(String::as_str))
        .chain(sorted_discovered);
    for namespace in all {
        if !is_namespace_name(namespace) {
            tracing::warn!(namespace, "ignoring an invalid namespace name");
            continue;
        }
        if !candidates.iter().any(|known| known == namespace) {
            candidates.push(namespace.to_string());
        }
    }
    let cap = cap.max(1);
    let untracked = if candidates.len() > cap {
        candidates.split_off(cap)
    } else {
        Vec::new()
    };
    NamespacePlan {
        tracked: candidates,
        untracked,
    }
}

impl NamespacePlan {
    /// The namespaces to watch, in priority order.
    pub fn tracked(&self) -> &[String] {
        &self.tracked
    }

    /// The candidates past the cap ("non suivi").
    pub fn untracked(&self) -> &[String] {
        &self.untracked
    }

    /// The number of candidates, tracked or not.
    pub fn total(&self) -> usize {
        self.tracked.len() + self.untracked.len()
    }

    /// Whether `namespace` is watched. A namespace that is not a candidate is untracked.
    pub fn tracking(&self, namespace: &str) -> NamespaceTracking {
        if self.tracked.iter().any(|known| known == namespace) {
            NamespaceTracking::Tracked
        } else {
            NamespaceTracking::Untracked
        }
    }

    /// The "50 namespaces of 83 (cap)" notice, when the cap left candidates out.
    pub fn cap_notice(&self) -> Option<NamespaceCapReached> {
        (!self.untracked.is_empty()).then(|| NamespaceCapReached {
            tracked: self.tracked.len(),
            total: self.total(),
        })
    }
}

/// The namespace cap was reached (`rbac.namespace_cap`): shown as a cap, never as a
/// lack of rights.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NamespaceCapReached {
    /// The namespaces watched.
    pub tracked: usize,
    /// Every candidate.
    pub total: usize,
}

impl HasCode for NamespaceCapReached {
    fn code(&self) -> Code {
        Code::RbacNamespaceCap
    }

    fn params(&self) -> Params {
        params_of([
            (param::COUNT, Some(self.tracked.to_string())),
            (param::TOTAL, Some(self.total.to_string())),
        ])
    }
}

/// A refused access, described for the user (`rbac.forbidden`): "list, watch secrets
/// in payments refused for `<user>`".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// The engine kind of the refused type.
    pub kind: Kind,
    /// The refused verbs, in request order (`list`, `watch`).
    pub verbs: Vec<String>,
    /// The resource as `kubectl auth can-i` takes it: `secrets` for the core group,
    /// `externalsecrets.external-secrets.io` for another group.
    pub resource: String,
    /// The namespace, `None` for a cluster-wide request.
    pub namespace: Option<String>,
    /// The user seen by SelfSubjectReview, when confirmed.
    pub user: Option<String>,
}

impl Refusal {
    /// A refusal of `verbs` on the resource of `spec`.
    pub fn new(
        spec: &ResourceSpec,
        verbs: &[&str],
        namespace: Option<&str>,
        user: Option<&ConfirmedIdentity>,
    ) -> Refusal {
        let resource = if spec.group.is_empty() {
            spec.plural.clone()
        } else {
            format!("{}.{}", spec.plural, spec.group)
        };
        Refusal {
            kind: spec.kind,
            verbs: verbs.iter().map(|verb| verb.to_string()).collect(),
            resource,
            namespace: namespace.map(str::to_string),
            user: user.map(|identity| identity.username.clone()),
        }
    }

    /// A refused list and watch (a watch, cluster-wide or in one namespace).
    pub fn list_watch(
        spec: &ResourceSpec,
        namespace: Option<&str>,
        user: Option<&ConfirmedIdentity>,
    ) -> Refusal {
        Refusal::new(spec, &["list", "watch"], namespace, user)
    }

    /// A refused targeted GET.
    pub fn get(
        spec: &ResourceSpec,
        namespace: Option<&str>,
        user: Option<&ConfirmedIdentity>,
    ) -> Refusal {
        Refusal::new(spec, &["get"], namespace, user)
    }

    /// The `kubectl auth can-i` check to copy, for the first refused verb.
    pub fn can_i(&self) -> CanICheck {
        CanICheck {
            verb: self
                .verbs
                .first()
                .cloned()
                .unwrap_or_else(|| "get".to_string()),
            resource: self.resource.clone(),
            namespace: self.namespace.clone(),
        }
    }
}

impl HasCode for Refusal {
    fn code(&self) -> Code {
        Code::RbacForbidden
    }

    fn params(&self) -> Params {
        let verbs = (!self.verbs.is_empty()).then(|| self.verbs.join(", "));
        params_of([
            (param::KIND, Some(self.kind.as_str().to_string())),
            (param::VERB, verbs),
            (param::RESOURCE, Some(self.resource.clone())),
            (param::NAMESPACE, self.namespace.clone()),
            (param::USER, self.user.clone()),
        ])
    }
}

/// `kubectl auth can-i <verb> <resource> [-n <namespace>]` (`fix.check_can_i`); the UI
/// adds the context. The app never runs it (read only).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanICheck {
    /// One verb.
    pub verb: String,
    /// The resource (see [`Refusal::resource`]).
    pub resource: String,
    /// The namespace, `None` for a cluster-wide check.
    pub namespace: Option<String>,
}

impl CanICheck {
    /// The command line to copy, with `--context=` when `context` is given and
    /// `--all-namespaces` for a cluster-wide check. Values are quoted for a POSIX
    /// shell; `None` when a value holds a control character (never copy a
    /// command that would run something else).
    pub fn command_line(&self, context: Option<&str>) -> Option<String> {
        let mut words = vec![
            "kubectl".to_string(),
            "auth".to_string(),
            "can-i".to_string(),
            shell_word(&self.verb)?,
            shell_word(&self.resource)?,
        ];
        match &self.namespace {
            Some(namespace) => words.push(format!("--namespace={}", shell_word(namespace)?)),
            None => words.push("--all-namespaces".to_string()),
        }
        if let Some(context) = context {
            words.push(format!("--context={}", shell_word(context)?));
        }
        Some(words.join(" "))
    }
}

impl HasCode for CanICheck {
    fn code(&self) -> Code {
        Code::FixCheckCanI
    }

    fn params(&self) -> Params {
        params_of([
            (param::VERB, Some(self.verb.clone())),
            (param::RESOURCE, Some(self.resource.clone())),
            (param::NAMESPACE, self.namespace.clone()),
        ])
    }
}

/// Whether `name` is a namespace name (an RFC 1123 DNS label).
fn is_namespace_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAMESPACE_LEN
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        && !name.starts_with('-')
        && !name.ends_with('-')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_real_answer_wins_over_the_hint() {
        use Allowance::*;
        assert_eq!(
            TypeAccess::from_evidence(Some(Allowed), Some(ObservedAccess::Forbidden)),
            TypeAccess::Unreadable
        );
        assert_eq!(
            TypeAccess::from_evidence(Some(Denied), Some(ObservedAccess::Listed)),
            TypeAccess::Readable
        );
        assert_eq!(
            TypeAccess::from_evidence(Some(Unknown), None),
            TypeAccess::Confirming
        );
        assert_eq!(
            TypeAccess::from_evidence(None, None),
            TypeAccess::Confirming
        );
        assert_eq!(
            TypeAccess::from_evidence(Some(Denied), None),
            TypeAccess::Unreadable
        );
    }

    #[test]
    fn candidates_keep_priority_and_drop_duplicates_and_invalid_names() {
        let configured = vec![
            "team-b".to_string(),
            "payments".to_string(),
            "Bad_Name".to_string(),
        ];
        let discovered = vec![
            "zeta".to_string(),
            "alpha".to_string(),
            "team-b".to_string(),
        ];
        let plan = plan_namespaces(Some("payments"), &configured, &discovered, 50);
        assert_eq!(plan.tracked(), ["payments", "team-b", "alpha", "zeta"]);
        assert!(plan.untracked().is_empty());
        assert_eq!(plan.cap_notice(), None);
        assert_eq!(plan.tracking("other"), NamespaceTracking::Untracked);
    }

    #[test]
    fn a_zero_cap_still_watches_the_context_namespace() {
        let plan = plan_namespaces(Some("payments"), &["a".to_string()], &[], 0);
        assert_eq!(plan.tracked(), ["payments"]);
        assert_eq!(plan.untracked(), ["a"]);
    }

    #[test]
    fn shell_words_are_quoted() {
        assert_eq!(shell_word("payments").as_deref(), Some("payments"));
        assert_eq!(
            shell_word("arn:aws:eks:eu-west-1:1:cluster/prod").as_deref(),
            Some("arn:aws:eks:eu-west-1:1:cluster/prod")
        );
        assert_eq!(shell_word("my ctx").as_deref(), Some("'my ctx'"));
        assert_eq!(shell_word("it's").as_deref(), Some(r"'it'\''s'"));
        assert_eq!(shell_word("a\nb"), None);
        assert_eq!(shell_word(""), None);
    }
}
