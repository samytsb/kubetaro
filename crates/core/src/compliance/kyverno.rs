//! The rules of Kyverno, in its two families, and their exceptions (read in the sources of its
//! versions 1.13 to 1.20).
//!
//! - **The first family** (`kyverno.io`) has a mode for the whole policy, one for each of its
//!   rules since 1.13, and others for some namespaces. Kyverno 1.20 keeps the objects, applies
//!   none of them, and writes it in their status: `Ready` is `False`, for the reason
//!   `Unsupported`.
//! - **The second one** (`policies.kyverno.io`) has a list of actions. None is `Deny`.

use kd_api::compliance::{
    ExceptionCovers, ModeFixed, PolicyDoes, PolicyFamily, PolicyHealth, PolicyMode, PolicyOverride,
    PolicyPart, PolicyStance, PolicyTargets,
};
use kd_api::scans::FlawSeverity;
use serde_json::Value;

use super::exception::{self, Exception};
use super::wire::{
    Definition, MAX_PARTS, add_names, annotation, engine_words, list, manager, names, raw,
    says_something, stance_of, time, words,
};
use crate::scans::clean;

/// The reason of the status Kyverno 1.20 writes on the policies it does not apply any more.
const UNSUPPORTED: &str = "Unsupported";

/// What the annotations of a policy say of it.
fn described(policy: &Value) -> (String, String, FlawSeverity) {
    let said = |name: &str| {
        annotation(policy, &format!("policies.kyverno.io/{name}"))
            .map(clean)
            .unwrap_or_default()
    };
    (
        said("title"),
        said("description"),
        FlawSeverity::parse(&said("severity")),
    )
}

/// Whether the switch at `pointer` is on: it is, unless it says otherwise.
fn is_on(policy: &Value, pointer: &str) -> bool {
    policy.pointer(pointer).and_then(Value::as_bool) != Some(false)
}

// ---------------------------------------------------------------- the first family

/// The mode a value of the first family stands for.
fn old_mode(action: &str, warns: bool) -> Option<PolicyMode> {
    if action.eq_ignore_ascii_case("enforce") {
        Some(PolicyMode::Block)
    } else if action.eq_ignore_ascii_case("audit") && warns {
        Some(PolicyMode::Warn)
    } else if action.eq_ignore_ascii_case("audit") {
        Some(PolicyMode::Observe)
    } else {
        None
    }
}

/// Where the rules of a policy that have a mode write it: their place in `spec.rules`, and the
/// one of the first signature check when it is one.
pub(super) fn own_actions(rule: &Value) -> Vec<String> {
    let mut found = Vec::new();
    if rule.get("validate").is_some_and(|own| !own.is_null()) {
        found.push("/validate/failureAction".to_string());
    }
    found.extend(
        list(rule, "/verifyImages")
            .enumerate()
            .map(|(at, _)| format!("/verifyImages/{at}/failureAction")),
    );
    found
}

fn old_does(rule: &Value) -> PolicyDoes {
    let has = |name: &str| rule.get(name).is_some_and(|own| !own.is_null());
    if has("validate") {
        PolicyDoes::Checks
    } else if has("verifyImages") {
        PolicyDoes::ChecksImages
    } else if has("generate") {
        PolicyDoes::Creates
    } else {
        PolicyDoes::Changes
    }
}

fn old_overrides(holder: Option<&Value>, warns: bool, found: &mut Vec<PolicyOverride>) {
    for entry in holder.and_then(Value::as_array).into_iter().flatten() {
        let Some(mode) = raw(entry, "/action").and_then(|action| old_mode(action, warns)) else {
            continue;
        };
        let new = PolicyOverride {
            mode,
            namespaces: names(entry, "/namespaces"),
            by_labels: says_something(entry, "/namespaceSelector"),
        };
        if !found.contains(&new) && found.len() < MAX_PARTS {
            found.push(new);
        }
    }
}

/// What the block `match` or `exclude` of a rule picks: its filters, one or the other. The
/// entries of `all` must hold together: they are the parts of one filter.
fn filters(block: &Value) -> Vec<Vec<&Value>> {
    let whole = says_something(block, "/resources").then_some(block);
    let any = list(block, "/any").chain(whole).map(|filter| vec![filter]);
    let all: Vec<&Value> = list(block, "/all").collect();
    any.chain((!all.is_empty()).then_some(all)).collect()
}

fn old_targets(rules: &[&Value]) -> PolicyTargets {
    let mut targets = PolicyTargets::default();
    let mut everywhere = false;
    for rule in rules {
        let Some(block) = rule.get("match") else {
            continue;
        };
        for parts in filters(block) {
            let said = |pointer: &str| -> Vec<String> {
                parts.iter().flat_map(|part| names(part, pointer)).collect()
            };
            add_names(&mut targets.kinds, said("/resources/kinds"));
            let own = said("/resources/namespaces");
            let labels = parts
                .iter()
                .any(|part| says_something(part, "/resources/namespaceSelector"));
            match (own.is_empty(), labels) {
                (true, true) => targets.by_labels = true,
                (true, false) => everywhere = true,
                // Those of these names that have the labels.
                (false, true) => targets.narrowed = true,
                (false, false) => {}
            }
            add_names(&mut targets.namespaces, own);
            let narrow = [
                "/resources/name",
                "/resources/names",
                "/resources/selector",
                "/resources/annotations",
                "/resources/operations",
                "/subjects",
                "/roles",
                "/clusterRoles",
            ];
            let narrows = |part: &&Value| narrow.iter().any(|field| says_something(part, field));
            targets.narrowed |= parts.len() > 1 || parts.iter().any(narrows);
        }
        targets.narrowed |=
            says_something(rule, "/preconditions") || says_something(rule, "/celPreconditions");
        for parts in rule.get("exclude").into_iter().flat_map(filters) {
            let [filter] = parts.as_slice() else {
                targets.narrowed = true;
                continue;
            };
            let own = names(filter, "/resources/namespaces");
            let only = filter
                .get("resources")
                .and_then(Value::as_object)
                .is_some_and(|fields| fields.len() == 1)
                && !["/subjects", "/roles", "/clusterRoles"]
                    .iter()
                    .any(|field| says_something(filter, field));
            if only && !own.is_empty() {
                add_names(&mut targets.excluded, own);
            } else {
                targets.narrowed = true;
            }
        }
    }
    // One rule of all the namespaces is enough for the policy to reach them all.
    if everywhere {
        targets.namespaces.clear();
        targets.by_labels = false;
    }
    targets
}

fn old_health(policy: &Value) -> PolicyHealth {
    let ready = list(policy, "/status/conditions")
        .find(|condition| raw(condition, "/type") == Some("Ready"));
    let Some(ready) = ready else {
        // Kyverno before 1.8 has only this one.
        return match policy.pointer("/status/ready").and_then(Value::as_bool) {
            Some(true) => PolicyHealth::Ready,
            Some(false) => PolicyHealth::NotReady(String::new()),
            None => PolicyHealth::Silent,
        };
    };
    if raw(ready, "/reason") == Some(UNSUPPORTED) {
        return PolicyHealth::NotApplied;
    }
    match raw(ready, "/status") {
        Some("True") => PolicyHealth::Ready,
        Some("False") => PolicyHealth::NotReady(engine_words(ready, "/message")),
        _ => PolicyHealth::Silent,
    }
}

/// The description of a rule, or else the message of its parts when those that have one say the
/// same: the message of one part says nothing of who breaks another one.
fn says_or_all(description: String, messages: impl Iterator<Item = String>) -> String {
    if !description.is_empty() {
        return description;
    }
    let mut messages = messages.filter(|message| !message.is_empty());
    let first = messages.next().unwrap_or_default();
    if messages.all(|message| message == first) {
        first
    } else {
        String::new()
    }
}

/// Reads a `ClusterPolicy` or a `Policy`.
pub(super) fn read_old(policy: &Value, kind: &str) -> Option<Definition> {
    let name = raw(policy, "/metadata/name")?.to_string();
    let warns = policy.pointer("/spec/emitWarning").and_then(Value::as_bool);
    let whole = raw(policy, "/spec/validationFailureAction").unwrap_or("Audit");
    let rules: Vec<&Value> = list(policy, "/spec/rules").collect();
    let mut overrides = Vec::new();
    old_overrides(
        policy.pointer("/spec/validationFailureActionOverrides"),
        warns == Some(true),
        &mut overrides,
    );
    let mut parts = Vec::new();
    let mut modes = Vec::new();
    let mut strange = None;
    for rule in &rules {
        let mut own = Vec::new();
        for place in own_actions(rule) {
            let action = raw(rule, &place).unwrap_or(whole);
            match old_mode(action, warns == Some(true)) {
                Some(mode) => own.push(mode),
                None => strange = Some(clean(action)),
            }
        }
        old_overrides(
            rule.pointer("/validate/failureActionOverrides"),
            warns == Some(true),
            &mut overrides,
        );
        parts.push(PolicyPart {
            name: words(rule, "/name"),
            says: words(rule, "/validate/message"),
            does: old_does(rule),
            mode: own.iter().min().copied(),
        });
        modes.extend(own);
    }
    let main = [
        PolicyDoes::Checks,
        PolicyDoes::ChecksImages,
        PolicyDoes::Creates,
    ]
    .into_iter()
    .find(|does| parts.iter().any(|part| part.does == *does))
    .unwrap_or(PolicyDoes::Changes);
    let health = old_health(policy);
    let stance = match strange {
        Some(value) => PolicyStance::Other(value),
        None => stance_of(modes),
    };
    let fixed = if health == PolicyHealth::NotApplied {
        Some(ModeFixed::NotApplied)
    } else {
        fixed_by(&stance, is_on(policy, "/spec/admission"))
    };
    let offers = match fixed {
        Some(_) => Vec::new(),
        // An older Kyverno has no warning: its objects do not have the field.
        None if warns.is_none() => vec![PolicyMode::Block, PolicyMode::Observe],
        None => PolicyMode::ALL.to_vec(),
    };
    let (title, says, severity) = described(policy);
    let says = says_or_all(says, parts.iter().map(|part| part.says.clone()));
    let tolerates = rules
        .iter()
        .filter(|rule| rule.get("validate").is_some())
        .all(|rule| is_on(rule, "/validate/allowExistingViolations"));
    parts.truncate(MAX_PARTS);
    Some(Definition {
        family: PolicyFamily::KyvernoOld,
        kind: kind.to_string(),
        namespace: raw(policy, "/metadata/namespace").map(str::to_string),
        name,
        uid: raw(policy, "/metadata/uid")?.to_string(),
        title,
        says,
        severity,
        does: main,
        stance,
        overrides,
        offers,
        fixed,
        health,
        targets: old_targets(&rules),
        manager: manager(policy),
        background: is_on(policy, "/spec/background"),
        tolerates,
        audit: None,
        excluded: Vec::new(),
        parts,
    })
}

/// Why the mode cannot be changed, whatever the family.
fn fixed_by(stance: &PolicyStance, admission: bool) -> Option<ModeFixed> {
    match stance {
        PolicyStance::None => Some(ModeFixed::NoMode),
        PolicyStance::Other(_) => Some(ModeFixed::Unknown),
        PolicyStance::One(_) | PolicyStance::Mixed(_) if !admission => Some(ModeFixed::OnlyLater),
        PolicyStance::One(_) | PolicyStance::Mixed(_) => None,
    }
}

// ---------------------------------------------------------------- the second family

fn new_does(kind: &str) -> Option<PolicyDoes> {
    Some(match kind.strip_prefix("Namespaced").unwrap_or(kind) {
        "ValidatingPolicy" => PolicyDoes::Checks,
        "ImageValidatingPolicy" => PolicyDoes::ChecksImages,
        "MutatingPolicy" => PolicyDoes::Changes,
        "GeneratingPolicy" => PolicyDoes::Creates,
        "DeletingPolicy" => PolicyDoes::Deletes,
        _ => return None,
    })
}

/// The mode of a list of actions: an engine refuses, else warns, else only writes.
fn new_stance(policy: &Value) -> PolicyStance {
    let actions: Vec<&str> = list(policy, "/spec/validationActions")
        .filter_map(Value::as_str)
        .collect();
    if actions.is_empty() || actions.contains(&"Deny") {
        return PolicyStance::One(PolicyMode::Block);
    }
    if actions.contains(&"Warn") {
        return PolicyStance::One(PolicyMode::Warn);
    }
    if actions.contains(&"Audit") {
        return PolicyStance::One(PolicyMode::Observe);
    }
    PolicyStance::Other(clean(&actions.join(", ")))
}

fn new_targets(policy: &Value) -> PolicyTargets {
    let mut targets = PolicyTargets::default();
    let place = "/spec/matchConstraints";
    let excluded = says_something(policy, &format!("{place}/excludeResourceRules"));
    for rule in list(policy, &format!("{place}/resourceRules")) {
        add_names(&mut targets.kinds, names(rule, "/resources"));
        targets.narrowed |= says_something(rule, "/resourceNames");
    }
    targets.by_labels = says_something(policy, &format!("{place}/namespaceSelector"));
    targets.narrowed |= excluded
        || says_something(policy, &format!("{place}/objectSelector"))
        || says_something(policy, "/spec/matchConditions");
    targets
}

fn new_health(policy: &Value) -> PolicyHealth {
    let status = "/status/conditionStatus";
    match policy
        .pointer(&format!("{status}/ready"))
        .and_then(Value::as_bool)
    {
        Some(true) => PolicyHealth::Ready,
        Some(false) => {
            let why = list(policy, &format!("{status}/conditions"))
                .find(|condition| raw(condition, "/status") == Some("False"))
                .map(|condition| engine_words(condition, "/message"));
            PolicyHealth::NotReady(why.unwrap_or_default())
        }
        None => PolicyHealth::Silent,
    }
}

/// Reads a rule of the second family.
pub(super) fn read_new(policy: &Value, kind: &str) -> Option<Definition> {
    let name = raw(policy, "/metadata/name")?.to_string();
    let does = new_does(kind)?;
    let checks = matches!(does, PolicyDoes::Checks | PolicyDoes::ChecksImages);
    let stance = if checks {
        new_stance(policy)
    } else {
        PolicyStance::None
    };
    let evaluation = "/spec/evaluation";
    let fixed = fixed_by(
        &stance,
        is_on(policy, &format!("{evaluation}/admission/enabled")),
    );
    let (title, says, severity) = described(policy);
    let messages = list(policy, "/spec/validations").map(|own| words(own, "/message"));
    let says = says_or_all(says, messages);
    // Another engine evaluates it, on what is not an object of the cluster.
    let elsewhere = raw(policy, &format!("{evaluation}/mode"))
        .is_some_and(|mode| !mode.eq_ignore_ascii_case("kubernetes"));
    Some(Definition {
        family: PolicyFamily::Kyverno,
        kind: kind.to_string(),
        namespace: raw(policy, "/metadata/namespace").map(str::to_string),
        name,
        uid: raw(policy, "/metadata/uid")?.to_string(),
        title,
        says,
        severity,
        does,
        parts: Vec::new(),
        overrides: Vec::new(),
        offers: match fixed {
            Some(_) => Vec::new(),
            None => PolicyMode::ALL.to_vec(),
        },
        fixed,
        stance,
        health: new_health(policy),
        targets: new_targets(policy),
        manager: manager(policy),
        background: is_on(policy, &format!("{evaluation}/background/enabled")) && !elsewhere,
        tolerates: false,
        audit: None,
        excluded: Vec::new(),
    })
}

// ---------------------------------------------------------------- the exceptions

/// The rule an exception is for, as an exception names it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) struct PolicyRef {
    pub(super) family: PolicyFamily,
    /// Its kind; `None`: the first family does not say it, it says the namespace.
    pub(super) kind: Option<String>,
    pub(super) namespace: Option<String>,
    pub(super) name: String,
}

impl PolicyRef {
    /// Whether it is for `rule`: by its kind and its name in the second family, wherever the
    /// rule is.
    pub(super) fn is(&self, rule: &Definition) -> bool {
        self.family == rule.family
            && self.name == rule.name
            && match &self.kind {
                Some(kind) => *kind == rule.kind,
                None => self.namespace == rule.namespace,
            }
    }
}

/// Reads a `PolicyException` of either family.
pub(super) fn read_exception(object: &Value, family: PolicyFamily) -> Option<Exception> {
    let namespace = raw(object, "/metadata/namespace")?.to_string();
    let (rules, covers) = match family {
        PolicyFamily::KyvernoOld => (old_refs(object), old_covers(object)),
        PolicyFamily::Kyverno => (
            list(object, "/spec/policyRefs")
                .filter_map(|reference| {
                    Some(PolicyRef {
                        family,
                        kind: Some(raw(reference, "/kind")?.to_string()),
                        namespace: None,
                        name: raw(reference, "/name")?.to_string(),
                    })
                })
                .collect(),
            exception::covers_of_conditions(object),
        ),
        PolicyFamily::Gatekeeper => return None,
    };
    let reason = annotation(object, exception::REASON)
        .or_else(|| raw(object, "/spec/properties/reason"))
        .or_else(|| annotation(object, "policies.kyverno.io/description"))
        .map(clean)
        .unwrap_or_default();
    Some(Exception {
        family,
        name: raw(object, "/metadata/name")?.to_string(),
        uid: raw(object, "/metadata/uid").unwrap_or_default().to_string(),
        namespace,
        rules,
        covers,
        reason,
        ends_at: time(object, "/spec/expiresAt"),
    })
}

fn old_refs(object: &Value) -> Vec<PolicyRef> {
    list(object, "/spec/exceptions")
        .filter_map(|entry| raw(entry, "/policyName"))
        .map(|name| {
            let (namespace, name) = match name.split_once('/') {
                Some((namespace, name)) => (Some(namespace.to_string()), name),
                None => (None, name),
            };
            PolicyRef {
                family: PolicyFamily::KyvernoOld,
                kind: None,
                namespace,
                name: name.to_string(),
            }
        })
        .collect()
}

fn old_covers(object: &Value) -> ExceptionCovers {
    if says_something(object, "/spec/conditions") {
        return ExceptionCovers::Written;
    }
    let Some(block) = object.pointer("/spec/match") else {
        return ExceptionCovers::Written;
    };
    if let Some(workload) = exception::workload_of_filters(block) {
        return workload;
    }
    let (mut kinds, mut namespaces, mut found) = (Vec::new(), Vec::new(), Vec::new());
    let mut open = false;
    for parts in filters(block) {
        let [filter] = parts.as_slice() else {
            return ExceptionCovers::Written;
        };
        let more = [
            "/resources/name",
            "/resources/selector",
            "/resources/namespaceSelector",
            "/resources/annotations",
            "/resources/operations",
            "/subjects",
            "/roles",
            "/clusterRoles",
        ];
        if more.iter().any(|field| says_something(filter, field)) {
            return ExceptionCovers::Written;
        }
        add_names(&mut kinds, names(filter, "/resources/kinds"));
        let own = names(filter, "/resources/namespaces");
        open |= own.is_empty();
        add_names(&mut namespaces, own);
        add_names(&mut found, names(filter, "/resources/names"));
    }
    if open {
        namespaces.clear();
    }
    let all = |kinds: &[String]| kinds.is_empty() || kinds == ["*"];
    match (all(&kinds), found.is_empty(), namespaces.is_empty()) {
        (true, true, true) => ExceptionCovers::Everything,
        (true, true, false) => ExceptionCovers::Namespaces { namespaces },
        _ => ExceptionCovers::Named {
            kinds,
            namespaces,
            names: found,
        },
    }
}
