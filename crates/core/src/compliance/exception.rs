//! The exceptions of Kyverno the app writes, and how it reads them again.
//!
//! - **For a namespace**, or for one workload of it: its own object and the Pods it makes, and no
//!   other. A Deployment `api` must not take `api-gateway` with it, so the names of its Pods are
//!   written by the number of their characters in the first family, and their owner is asked for
//!   in the second one.
//! - **The condition of the second family** is CEL. Kyverno refuses every rule an exception is
//!   for when the exception fails: the condition only reads fields it has asked for.
//! - **An exception somebody else wrote** is said in words when it has the same form, and only by
//!   its YAML otherwise.
//! - **The reason** is the annotation [`REASON`], which every tool reads.

use kd_api::UnixMillis;
use kd_api::compliance::{
    ExceptionCovers, ExceptionFor, KYVERNO_EXCEPTIONS, KYVERNO_GROUP, KYVERNO_OLD_GROUP,
    MAX_REASON_CHARS, NewException, PolicyFamily,
};
use serde_json::{Value, json};

use super::kyverno::PolicyRef;
use super::wire::{list, names, raw, says_something, stands_for};
use crate::confirmed::WriteObject;
use crate::model::State;
use crate::scans::{Named, Runs};

/// Why the exception exists.
pub(super) const REASON: &str = "kubernetes.io/description";

/// The longest name of an object.
const MAX_NAME: usize = 253;

/// An exception, as it is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exception {
    pub(super) family: PolicyFamily,
    pub(super) namespace: String,
    pub(super) name: String,
    pub(super) uid: String,
    /// The rules it is for.
    pub(super) rules: Vec<PolicyRef>,
    pub(super) covers: ExceptionCovers,
    pub(super) reason: String,
    pub(super) ends_at: Option<UnixMillis>,
}

/// How the Pods of a workload are named after it: the hash of a revision has 8 to 10
/// characters, the end of a Pod 5.
fn pod_names(kind: &str, name: &str) -> Vec<String> {
    let after = |ends: &[&str]| ends.iter().map(|end| format!("{name}-{end}")).collect();
    match kind {
        "Pod" => vec![name.to_string()],
        "Deployment" | "Rollout" => {
            after(&["????????-?????", "?????????-?????", "??????????-?????"])
        }
        "StatefulSet" => after(&["?", "??", "???"]),
        "CronJob" => after(&["????????-?????"]),
        // Its static Pods: the name of their file, then the one of the Node.
        "Node" => vec![format!("*-{name}")],
        // A DaemonSet, a Job, a ReplicaSet.
        _ => after(&["?????"]),
    }
}

/// The workload that made a Pod or a ReplicaSet that is gone, by its name: the one of `living`
/// with the longest name that fits, so that `api` takes no Pod of `api-gateway`.
pub(super) fn made_by<'a>(
    kind: &str,
    name: &str,
    living: impl Iterator<Item = &'a Named>,
) -> Option<&'a Named> {
    let fits = |(own, of): &Named| {
        let names = match (kind, own.as_str()) {
            ("Pod", _) => pod_names(own, of),
            ("ReplicaSet", "Deployment" | "Rollout") => ["????????", "?????????", "??????????"]
                .map(|hash| format!("{of}-{hash}"))
                .to_vec(),
            _ => Vec::new(),
        };
        names.iter().any(|pattern| stands_for(pattern, name))
    };
    living
        .filter(|own| fits(own))
        .max_by_key(|(own, of)| (of.len(), own))
}

/// What the Pods of a workload are made by, when it is not the workload itself: a kind, and the
/// end its name has after the one of the workload.
fn between(kind: &str) -> Option<(&'static str, &'static str)> {
    match kind {
        "Deployment" | "Rollout" => Some(("ReplicaSet", "[a-z0-9]+")),
        "CronJob" => Some(("Job", "[0-9]+")),
        _ => None,
    }
}

/// `text` in a string of CEL. A name of Kubernetes has nothing to escape: another text has no
/// expression.
fn quoted(text: &str) -> Option<String> {
    let plain = !text.is_empty()
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_'));
    plain.then(|| format!("'{text}'"))
}

/// The condition of the second family for `target`. `None`: a name of it is not one.
pub(super) fn condition(target: &ExceptionFor) -> Option<String> {
    let here = format!(
        "object != null && has(object.metadata.namespace) && object.metadata.namespace == {}",
        quoted(&target.namespace)?
    );
    let Some((kind, name)) = &target.workload else {
        return Some(here);
    };
    let (own_kind, own_name) = (quoted(kind)?, quoted(name)?);
    let itself = format!(
        "(object.kind == {own_kind} && has(object.metadata.name) && object.metadata.name == {own_name})"
    );
    if kind == "Pod" {
        return Some(format!("{here} && {itself}"));
    }
    let mut owner = format!("(owner.kind == {own_kind} && owner.name == {own_name})");
    if let Some((made, end)) = between(kind) {
        let name = name.replace('.', "[.]");
        owner =
            format!("{owner} || (owner.kind == '{made}' && owner.name.matches('^{name}-{end}$'))");
    }
    Some(format!(
        "{here} && ({itself} || (has(object.metadata.ownerReferences) && \
         object.metadata.ownerReferences.exists(owner, {owner})))"
    ))
}

/// What the conditions of an exception of the second family cover: one the app would write is
/// said in words.
pub(super) fn covers_of_conditions(object: &Value) -> ExceptionCovers {
    // It lets some images or some values through, and nothing else.
    if ["/spec/images", "/spec/allowedValues", "/spec/validations"]
        .iter()
        .any(|field| says_something(object, field))
    {
        return ExceptionCovers::Written;
    }
    let mut conditions = list(object, "/spec/matchConditions");
    let Some(first) = conditions.next() else {
        return ExceptionCovers::Everything;
    };
    if conditions.next().is_some() {
        return ExceptionCovers::Written;
    }
    raw(first, "/expression")
        .and_then(target_of)
        .map_or(ExceptionCovers::Written, |target| match target.workload {
            Some((kind, name)) => ExceptionCovers::Workload {
                namespace: target.namespace,
                kind,
                name,
            },
            None => ExceptionCovers::Namespaces {
                namespaces: vec![target.namespace],
            },
        })
}

/// The target of a condition the app wrote: its names are taken out of it, and the condition they
/// make must be the same.
fn target_of(expression: &str) -> Option<ExceptionFor> {
    let after = |mark: &str| {
        let (_, rest) = expression.split_once(mark)?;
        let (text, _) = rest.split_once('\'')?;
        Some(text.to_string())
    };
    let namespace = after("object.metadata.namespace == '")?;
    let workload = after("object.kind == '").zip(after("object.metadata.name == '"));
    let target = ExceptionFor {
        namespace,
        workload,
    };
    (condition(&target).as_deref() == Some(expression.trim())).then_some(target)
}

/// The filters of the first family for `target`.
fn filters(target: &ExceptionFor) -> Value {
    let namespaces = [&target.namespace];
    let filter = |kinds: &[&str], names: Option<Vec<String>>| {
        let mut resources = json!({ "kinds": kinds, "namespaces": namespaces });
        if let Some(names) = names {
            resources["names"] = json!(names);
        }
        json!({ "resources": resources })
    };
    let any = match &target.workload {
        None => vec![filter(&["*"], None)],
        Some((kind, name)) if kind == "Pod" => {
            vec![filter(&["Pod"], Some(vec![name.clone()]))]
        }
        Some((kind, name)) => vec![
            filter(&[kind.as_str()], Some(vec![name.clone()])),
            filter(&["Pod"], Some(pod_names(kind, name))),
        ],
    };
    json!({ "any": any })
}

/// The workload the filters of an exception of the first family are for, when they are the ones
/// the app would write.
pub(super) fn workload_of_filters(block: &Value) -> Option<ExceptionCovers> {
    let first = list(block, "/any").next()?;
    let one = |pointer: &str| {
        let mut found = names(first, pointer);
        (found.len() == 1).then(|| found.remove(0))
    };
    let (kind, name) = (one("/resources/kinds")?, one("/resources/names")?);
    let namespace = one("/resources/namespaces")?;
    let target = ExceptionFor {
        namespace: namespace.clone(),
        workload: Some((kind.clone(), name.clone())),
    };
    // A server can add nothing to it but empty fields.
    let own = |block: &Value| -> Vec<[Vec<String>; 3]> {
        list(block, "/any")
            .map(|filter| {
                ["kinds", "namespaces", "names"]
                    .map(|field| names(filter, &format!("/resources/{field}")))
            })
            .collect()
    };
    let plain = !says_something(block, "/all") && own(block) == own(&filters(&target));
    plain.then_some(ExceptionCovers::Workload {
        namespace,
        kind,
        name,
    })
}

/// The name of the exception of `rule` for `target`: always the same, so a second one is
/// refused. Two rules can have one name, so it has the kind and the namespace of the rule, and
/// a `.` between its parts: a namespace has none.
fn name_for(rule: &WriteObject, target: &ExceptionFor) -> String {
    let mut parts = vec![rule.kind_name.to_ascii_lowercase()];
    parts.extend(rule.namespace.clone());
    parts.extend([rule.name.clone(), target.namespace.clone()]);
    if let Some((kind, workload)) = &target.workload {
        parts.extend([kind.to_ascii_lowercase(), workload.clone()]);
    }
    let mut name = parts.join(".");
    name.truncate(MAX_NAME);
    name.trim_end_matches(['-', '.']).to_string()
}

/// The reason, as it is written: one line, cut.
pub(super) fn reason_kept(reason: &str) -> String {
    let line = reason.split_whitespace().collect::<Vec<_>>().join(" ");
    kd_api::text::display_safe(&line)
        .chars()
        .take(MAX_REASON_CHARS)
        .collect()
}

/// The object that makes an exception of `rule` for `target`, in `namespace`. `None`: a name is
/// not one, or the family has no such object.
pub(super) fn exception_of(
    rule: &WriteObject,
    version: &str,
    namespace: &str,
    target: &ExceptionFor,
    reason: &str,
) -> Option<(NewException, Value)> {
    let family = PolicyFamily::of_group(&rule.group)?;
    let spec = match family {
        PolicyFamily::KyvernoOld => {
            let policy = match &rule.namespace {
                Some(own) => format!("{own}/{}", rule.name),
                None => rule.name.clone(),
            };
            json!({
                // Every rule of it, those Kyverno makes for the workloads included.
                "exceptions": [{ "policyName": policy, "ruleNames": ["*"] }],
                "match": filters(target),
            })
        }
        PolicyFamily::Kyverno => json!({
            "policyRefs": [{ "kind": rule.kind_name, "name": rule.name }],
            "matchConditions": [{ "name": "target", "expression": condition(target)? }],
        }),
        PolicyFamily::Gatekeeper => return None,
    };
    let group = match family {
        PolicyFamily::KyvernoOld => KYVERNO_OLD_GROUP,
        _ => KYVERNO_GROUP,
    };
    let new = NewException {
        group: group.to_string(),
        version: version.to_string(),
        namespace: namespace.to_string(),
        name: name_for(rule, target),
    };
    let object = json!({
        "apiVersion": format!("{group}/{version}"),
        "kind": "PolicyException",
        "metadata": {
            "name": new.name,
            "namespace": new.namespace,
            "annotations": { REASON: reason_kept(reason) },
        },
        "spec": spec,
    });
    Some((new, object))
}

/// The collection the object goes to.
pub(super) fn target_object(new: &NewException) -> WriteObject {
    WriteObject {
        group: new.group.clone(),
        version: new.version.clone(),
        plural: KYVERNO_EXCEPTIONS.to_string(),
        namespace: Some(new.namespace.clone()),
        name: new.name.clone(),
        uid: String::new(),
        kind_name: "PolicyException".to_string(),
    }
}

/// The other workloads of the namespace whose Pods have a name an exception of the first family
/// for `target` covers too: a name is all it has to tell them.
pub fn also_covered(state: &State, target: &ExceptionFor) -> Vec<String> {
    let Some((kind, name)) = &target.workload else {
        return Vec::new();
    };
    let patterns = pod_names(kind, name);
    let runs = Runs::of(state, std::slice::from_ref(&target.namespace));
    let mut found: Vec<String> = runs
        .pods(&target.namespace)
        .filter(|(pod, _)| patterns.iter().any(|pattern| stands_for(pattern, pod)))
        .filter(|(_, top)| top.0 != *kind || top.1 != *name)
        .map(|(_, top)| format!("{} {}", top.0, top.1))
        .collect();
    found.sort();
    found.dedup();
    found
}
