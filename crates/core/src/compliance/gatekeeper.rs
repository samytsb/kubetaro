//! The rules of Gatekeeper (read in the sources of its version 3.24): a model
//! (`ConstraintTemplate`) makes a kind, and each object of that kind is a rule.
//!
//! - **The mode** is `spec.enforcementAction`; without it the rule refuses. `scoped` gives one to
//!   each place where Gatekeeper looks.
//! - **Who breaks it** is in its own status, written by the audit: every violation is counted,
//!   the first ones only are listed (20 unless told otherwise).
//! - **An exception** is a namespace of `spec.match.excludedNamespaces`.

use std::collections::HashMap;

use kd_api::compliance::{
    ModeFixed, PolicyDoes, PolicyFamily, PolicyHealth, PolicyMode, PolicyPart, PolicyStance,
    PolicyTargets,
};
use kd_api::scans::{FlawSeverity, SCANS_MAX_ROWS};
use serde_json::Value;

use super::wire::{
    Audit, Definition, MAX_NAMES, MAX_PARTS, Violation, add_names, annotation, engine_words, list,
    manager, names, raw, says_something, stance_of, time, words,
};
use crate::scans::clean;

/// The place where Gatekeeper sees what comes.
const ADMISSION_POINT: &str = "validation.gatekeeper.sh";

/// The annotation that holds the reason of an exception, before its namespace: a constraint has
/// one object for all its exceptions. The part after the `/` has 63 characters at most, as a
/// namespace has.
pub(super) const REASON_PREFIX: &str = "exception.kubetaro/";

/// What a model says of the rules it makes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) struct Template {
    pub(super) title: String,
    pub(super) says: String,
    /// Why it makes no kind.
    pub(super) failed: Option<String>,
}

/// The models, by the kind they make.
pub(super) type Templates = HashMap<String, Template>;

/// Reads a `ConstraintTemplate`.
pub(super) fn read_template(object: &Value) -> Option<(String, Template)> {
    let kind = raw(object, "/spec/crd/spec/names/kind")?.to_string();
    let said = |name: &str| annotation(object, name).map(clean).unwrap_or_default();
    let failed = list(object, "/status/byPod")
        .flat_map(|pod| list(pod, "/errors"))
        .map(|error| engine_words(error, "/message"))
        .find(|error| !error.is_empty())
        .or_else(|| {
            let created = object.pointer("/status/created").and_then(Value::as_bool);
            (created == Some(false)).then(String::new)
        });
    Some((
        kind,
        Template {
            title: said("metadata.gatekeeper.sh/title"),
            says: said("description"),
            failed,
        },
    ))
}

/// The mode a value of Gatekeeper stands for.
fn mode_of(action: &str) -> Option<PolicyMode> {
    match action {
        "deny" => Some(PolicyMode::Block),
        "warn" => Some(PolicyMode::Warn),
        "dryrun" => Some(PolicyMode::Observe),
        _ => None,
    }
}

/// The value of a mode.
pub(super) fn action_of(mode: PolicyMode) -> &'static str {
    match mode {
        PolicyMode::Block => "deny",
        PolicyMode::Warn => "warn",
        PolicyMode::Observe => "dryrun",
    }
}

/// The places of a `scoped` rule, with the strongest mode each has.
fn places(constraint: &Value) -> Vec<PolicyPart> {
    let mut parts: Vec<PolicyPart> = Vec::new();
    for entry in list(constraint, "/spec/scopedEnforcementActions") {
        let mode = raw(entry, "/action").and_then(mode_of);
        for point in list(entry, "/enforcementPoints") {
            let name = words(point, "/name");
            if let Some(known) = parts.iter_mut().find(|part| part.name == name) {
                known.mode = known.mode.into_iter().chain(mode).min();
            } else if parts.len() < MAX_PARTS {
                parts.push(PolicyPart {
                    name,
                    says: String::new(),
                    does: PolicyDoes::Checks,
                    mode,
                });
            }
        }
    }
    parts
}

fn targets(constraint: &Value) -> PolicyTargets {
    let place = "/spec/match";
    let mut targets = PolicyTargets {
        namespaces: names(constraint, &format!("{place}/namespaces")),
        excluded: names(constraint, &format!("{place}/excludedNamespaces")),
        ..PolicyTargets::default()
    };
    for entry in list(constraint, &format!("{place}/kinds")) {
        add_names(&mut targets.kinds, names(entry, "/kinds"));
    }
    let says = |field: &str| says_something(constraint, &format!("{place}/{field}"));
    let labels = says("namespaceSelector");
    // With names too, it is those of them that have the labels.
    targets.by_labels = labels && targets.namespaces.is_empty();
    targets.narrowed = ["labelSelector", "name", "source"].into_iter().any(says)
        || (labels && !targets.by_labels)
        || raw(constraint, &format!("{place}/scope")).is_some_and(|scope| scope != "*");
    targets
}

fn health(constraint: &Value, template: Option<&Template>) -> PolicyHealth {
    if let Some(failed) = template.and_then(|template| template.failed.clone()) {
        return PolicyHealth::NotReady(failed);
    }
    let error = list(constraint, "/status/byPod")
        .flat_map(|pod| list(pod, "/errors"))
        .map(|error| engine_words(error, "/message"))
        .next();
    if let Some(error) = error {
        return PolicyHealth::NotReady(error);
    }
    let mut enforced = list(constraint, "/status/byPod")
        .filter_map(|pod| pod.get("enforced").and_then(Value::as_bool))
        .peekable();
    if enforced.peek().is_none() {
        PolicyHealth::Silent
    } else if enforced.any(|enforced| enforced) {
        PolicyHealth::Ready
    } else {
        PolicyHealth::NotReady(String::new())
    }
}

fn audit(constraint: &Value) -> Audit {
    let violations: Vec<Violation> = list(constraint, "/status/violations")
        .take(SCANS_MAX_ROWS)
        .filter_map(|violation| {
            Some(Violation {
                group: violation
                    .get("group")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                kind: words(violation, "/kind"),
                namespace: raw(violation, "/namespace").map(str::to_string),
                name: raw(violation, "/name").map(clean)?,
                message: engine_words(violation, "/message"),
            })
        })
        .collect();
    let listed = u32::try_from(violations.len()).unwrap_or(u32::MAX);
    let total = constraint
        .pointer("/status/totalViolations")
        .and_then(Value::as_u64)
        .map_or(0, |total| u32::try_from(total).unwrap_or(u32::MAX));
    Audit {
        at: time(constraint, "/status/auditTimestamp"),
        total: total.max(listed),
        violations,
    }
}

/// Reads a constraint, with the model of its kind when it was read.
pub(super) fn read_constraint(
    constraint: &Value,
    kind: &str,
    templates: &Templates,
) -> Option<Definition> {
    let template = templates.get(kind);
    let action = raw(constraint, "/spec/enforcementAction").unwrap_or("deny");
    let mut parts = Vec::new();
    let (stance, fixed) = if action == "scoped" {
        parts = places(constraint);
        // What the place that sees what comes does: the others only look at what exists.
        let comes = |part: &&PolicyPart| part.name == ADMISSION_POINT || part.name == "*";
        let own = parts
            .iter()
            .filter(comes)
            .filter_map(|part| part.mode)
            .min();
        let whole = stance_of(parts.iter().filter_map(|part| part.mode));
        let stance = match (own, whole) {
            (_, whole @ PolicyStance::One(_)) if parts.len() == 1 => whole,
            (Some(mode), _) => PolicyStance::Mixed(mode),
            (None, PolicyStance::None) => PolicyStance::Other(action.to_string()),
            // Nothing sees what comes: it can block nothing.
            (None, _) => PolicyStance::Mixed(PolicyMode::Observe),
        };
        (stance, Some(ModeFixed::ByPlace))
    } else {
        match mode_of(action) {
            Some(mode) => (PolicyStance::One(mode), None),
            None => (PolicyStance::Other(clean(action)), None),
        }
    };
    let own = |name: &str| annotation(constraint, name).map(clean).unwrap_or_default();
    let or_template = |own: String, of: fn(&Template) -> &String| {
        Some(own)
            .filter(|own| !own.is_empty())
            .or_else(|| template.map(|template| of(template).clone()))
            .unwrap_or_default()
    };
    let excluded = list(constraint, "/spec/match/excludedNamespaces")
        .filter_map(Value::as_str)
        .take(MAX_NAMES)
        .map(|namespace| {
            let reason = annotation(constraint, &format!("{REASON_PREFIX}{namespace}"));
            (namespace.to_string(), reason.map(clean).unwrap_or_default())
        })
        .collect();
    Some(Definition {
        family: PolicyFamily::Gatekeeper,
        kind: kind.to_string(),
        namespace: None,
        name: raw(constraint, "/metadata/name")?.to_string(),
        uid: raw(constraint, "/metadata/uid")?.to_string(),
        title: or_template(own("metadata.gatekeeper.sh/title"), |own| &own.title),
        says: or_template(own("description"), |own| &own.says),
        severity: FlawSeverity::Unknown,
        does: PolicyDoes::Checks,
        offers: match fixed {
            Some(_) => Vec::new(),
            None => PolicyMode::ALL.to_vec(),
        },
        fixed,
        stance,
        parts,
        overrides: Vec::new(),
        health: health(constraint, template),
        targets: targets(constraint),
        manager: manager(constraint),
        background: true,
        tolerates: false,
        audit: Some(audit(constraint)),
        excluded,
    })
}
