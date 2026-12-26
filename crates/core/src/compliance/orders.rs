//! The changes of a rule: its mode, and its exceptions.
//!
//! # Rules
//!
//! - **One `GET`** of the rule when the popup opens ([`read_order`]), one more when the order is
//!   confirmed ([`send_order`]): it leaves only if the rule is still the version the popup
//!   showed. The audit of Gatekeeper writes the status of a rule each minute, so its
//!   `metadata.generation` says it, not its `resourceVersion`.
//! - **One change**, which carries the uid and the `resourceVersion` read just before: a change
//!   in between is refused by the server (409).
//!   - The mode of the second family of Kyverno: `spec.validationActions`, with one action.
//!   - The mode of Gatekeeper: `spec.enforcementAction`.
//!   - The mode of the first family: a JSON patch of the actions that are another one, each where
//!     it is written. The overrides of some namespaces are left as they are, and the popup says
//!     so.
//!   - An exception of Kyverno is an object of its own: one `POST`.
//!   - An exception of Gatekeeper is a namespace of `spec.match.excludedNamespaces`, with its
//!     reason in an annotation of the rule.
//! - **Nothing is sent** when the rule is being deleted, when its engine does not apply it any
//!   more, when it has the mode already, when its mode is written by place, and when the engine
//!   takes no exception.

use http::Method;
use kd_api::Code;
use kd_api::compliance::{
    ExceptionFor, ExceptionPlace, ModeFixed, PolicyFacts, PolicyFamily, PolicyHealth, PolicyMode,
    PolicyOrder, PolicyStance, PolicyTool,
};
use serde_json::{Value, json};

use super::exception::{exception_of, reason_kept, target_object};
use super::gatekeeper::{REASON_PREFIX, Templates, action_of};
use super::kyverno::own_actions;
use super::read::{read_engine, read_rule};
use super::wire::{Definition, annotation, list, raw, stands_for};
use crate::confirmed::{
    JSON_PATCH_MEDIA_TYPE, MERGE_PATCH_MEDIA_TYPE, Refused, WriteObject, WriteStep, json_request,
    read_object, send_change,
};
use crate::create::CreateRequest;
use crate::live::{ApiRequest, ApiTransport};

/// What an order needs to know besides the rule.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OrderContext {
    /// The version the exceptions of the family of the rule are served in.
    pub exceptions: Option<String>,
    /// The namespace the engine of the rule runs in.
    pub engine_namespace: Option<String>,
}

/// Reads what `order` does to the rule `object`, for its popup.
pub async fn read_order(
    transport: &dyn ApiTransport,
    object: &WriteObject,
    order: &PolicyOrder,
    context: &OrderContext,
) -> Result<PolicyFacts, Refused> {
    let rule = read_object(transport, object).await?;
    checked(transport, object, &rule, order, context)
        .await
        .map(|(facts, _)| facts)
}

/// Sends `order`, confirmed on what the popup `shown`: the HTTP status of the accepted change.
/// The `WriteObject` of a refusal is the exception when it is what was refused.
pub async fn send_order(
    transport: &dyn ApiTransport,
    object: &WriteObject,
    order: &PolicyOrder,
    context: &OrderContext,
    shown: &PolicyFacts,
) -> Result<u16, Refused> {
    let rule = read_object(transport, object).await?;
    let (facts, change) = checked(transport, object, &rule, order, context).await?;
    let same = facts.generation == shown.generation
        && facts.stance == shown.stance
        && facts.creates == shown.creates
        && facts.place == shown.place;
    if !same {
        return Err(refused(object, Code::WriteConflict));
    }
    let invalid = || refused(object, Code::ProtectedInvalidTarget);
    match change {
        Change::Merge(body) => {
            let path = object.path().ok_or_else(invalid)?;
            let body = guarded(&rule, body);
            let request = json_request(Method::PATCH, &path, MERGE_PATCH_MEDIA_TYPE, &body)
                .ok_or_else(invalid)?;
            send_change(transport, object, request).await
        }
        Change::Patch(mut operations) => {
            let path = object.path().ok_or_else(invalid)?;
            for name in ["uid", "resourceVersion"] {
                if let Some(value) = rule.pointer(&format!("/metadata/{name}")) {
                    let guard = json!({
                        "op": "replace", "path": format!("/metadata/{name}"), "value": value,
                    });
                    operations.insert(0, guard);
                }
            }
            let body = Value::Array(operations);
            let request = json_request(Method::PATCH, &path, JSON_PATCH_MEDIA_TYPE, &body)
                .ok_or_else(invalid)?;
            send_change(transport, object, request).await
        }
        Change::Create { target, request } => send_change(transport, &target, *request)
            .await
            .map_err(|mut refused| {
                // The name is taken: the same exception was made already.
                if refused.status == Some(409) {
                    refused.code = Code::WriteExceptionExists;
                }
                refused
            }),
    }
}

/// The one request of an order.
enum Change {
    /// A merge patch of the rule.
    Merge(Value),
    /// A JSON patch of the rule.
    Patch(Vec<Value>),
    /// A new exception.
    Create {
        target: Box<WriteObject>,
        request: Box<ApiRequest>,
    },
}

fn refused(object: &WriteObject, code: Code) -> Refused {
    Refused::of(object, code, WriteStep::Read)
}

/// `body` for the rule as it was read, and no other.
fn guarded(rule: &Value, mut body: Value) -> Value {
    for name in ["uid", "resourceVersion"] {
        if let Some(value) = rule.pointer(&format!("/metadata/{name}")) {
            body["metadata"][name] = value.clone();
        }
    }
    body
}

/// What `order` does to `rule`, or why it cannot be done.
async fn checked(
    transport: &dyn ApiTransport,
    object: &WriteObject,
    rule: &Value,
    order: &PolicyOrder,
    context: &OrderContext,
) -> Result<(PolicyFacts, Change), Refused> {
    let no = |code: Code| refused(object, code);
    let family =
        PolicyFamily::of_group(&object.group).ok_or_else(|| no(Code::ProtectedInvalidTarget))?;
    let own = read_rule(rule, family, &object.kind_name, &Templates::new())
        .ok_or_else(|| no(Code::ProtectedInvalidTarget))?;
    if rule
        .pointer("/metadata/deletionTimestamp")
        .is_some_and(|at| !at.is_null())
    {
        return Err(no(Code::WriteBeingDeleted));
    }
    if own.health == PolicyHealth::NotApplied {
        return Err(no(Code::WritePolicyNotApplied));
    }
    let mut facts = PolicyFacts {
        family,
        generation: rule.pointer("/metadata/generation").and_then(Value::as_i64),
        stance: own.stance.clone(),
        parts: own.parts.clone(),
        overrides: own.overrides.clone(),
        manager: own.manager.clone(),
        tolerates: own.tolerates,
        in_engine: object.namespace.is_some() && object.namespace == context.engine_namespace,
        creates: None,
        place: ExceptionPlace::Unknown,
    };
    let change = match order {
        PolicyOrder::SetMode { mode } => set_mode(rule, &own, *mode).map_err(no)?,
        PolicyOrder::Except { target, reason } => {
            if reason_kept(reason).is_empty() {
                return Err(no(Code::ProtectedInvalidTarget));
            }
            if family == PolicyFamily::Gatekeeper {
                facts.place = ExceptionPlace::Anywhere;
                exclude(rule, target, reason).map_err(no)?
            } else {
                facts.place = match read_engine(transport, PolicyTool::Kyverno).await {
                    Ok(engine) => engine.place(family).clone(),
                    // Nobody knows whether it does something: the popup says it.
                    Err(_) => ExceptionPlace::Unknown,
                };
                let namespace = match &facts.place {
                    ExceptionPlace::Off => return Err(no(Code::WriteExceptionsOff)),
                    ExceptionPlace::NoNamespace => {
                        return Err(no(Code::WriteExceptionsNoNamespace));
                    }
                    ExceptionPlace::In(namespace) => namespace.clone(),
                    ExceptionPlace::Anywhere | ExceptionPlace::Unknown => target.namespace.clone(),
                };
                let version = context
                    .exceptions
                    .as_deref()
                    .ok_or_else(|| no(Code::ProtectedInvalidTarget))?;
                let (new, body) = exception_of(object, version, &namespace, target, reason)
                    .ok_or_else(|| no(Code::ProtectedInvalidTarget))?;
                let target = target_object(&new);
                let request = CreateRequest {
                    group: target.group.clone(),
                    version: target.version.clone(),
                    plural: target.plural.clone(),
                    namespace: target.namespace.clone(),
                    name: target.name.clone(),
                    kind_name: target.kind_name.clone(),
                    secret: false,
                    dry_run: false,
                    object: body,
                }
                .build()
                .ok_or_else(|| no(Code::ProtectedInvalidTarget))?;
                facts.creates = Some(new);
                Change::Create {
                    target: Box::new(target),
                    request: Box::new(request),
                }
            }
        }
        PolicyOrder::Unexcept { namespace } if family == PolicyFamily::Gatekeeper => {
            include(rule, namespace).map_err(no)?
        }
        // An exception of Kyverno is an object: it is deleted as any other.
        PolicyOrder::Unexcept { .. } => return Err(no(Code::ProtectedInvalidTarget)),
    };
    Ok((facts, change))
}

/// The change that gives `mode` to a rule.
fn set_mode(rule: &Value, own: &Definition, mode: PolicyMode) -> Result<Change, Code> {
    match own.fixed {
        Some(ModeFixed::NotApplied) => return Err(Code::WritePolicyNotApplied),
        Some(_) => return Err(Code::WritePolicyModeFixed),
        None => {}
    }
    if own.stance == PolicyStance::One(mode) {
        return Err(Code::WritePolicyModeSame);
    }
    if !own.offers.contains(&mode) {
        return Err(Code::WritePolicyModeFixed);
    }
    Ok(match own.family {
        PolicyFamily::Gatekeeper => Change::Merge(json!({
            "spec": { "enforcementAction": action_of(mode) },
        })),
        PolicyFamily::Kyverno => {
            let action = match mode {
                PolicyMode::Block => "Deny",
                PolicyMode::Warn => "Warn",
                PolicyMode::Observe => "Audit",
            };
            Change::Merge(json!({ "spec": { "validationActions": [action] } }))
        }
        PolicyFamily::KyvernoOld => Change::Patch(old_mode(rule, mode)),
    })
}

/// The actions of a policy of the first family that are another one, each where it is written.
fn old_mode(rule: &Value, mode: PolicyMode) -> Vec<Value> {
    const WHOLE: &str = "/spec/validationFailureAction";
    const WARNS: &str = "/spec/emitWarning";
    let written = raw(rule, WHOLE);
    // An old Kyverno writes them in lower case only.
    let lower = written.is_some_and(|action| action.starts_with(|c: char| c.is_ascii_lowercase()));
    let action = match (mode == PolicyMode::Block, lower) {
        (true, false) => "Enforce",
        (true, true) => "enforce",
        (false, false) => "Audit",
        (false, true) => "audit",
    };
    let other = |own: &str| !own.eq_ignore_ascii_case(action);
    let mut operations = Vec::new();
    let mut inherits = false;
    for (at, own) in list(rule, "/spec/rules").enumerate() {
        for place in own_actions(own) {
            match raw(own, &place) {
                Some(own) if other(own) => operations.push(json!({
                    "op": "replace", "path": format!("/spec/rules/{at}{place}"), "value": action,
                })),
                Some(_) => {}
                None => inherits = true,
            }
        }
    }
    if inherits && other(written.unwrap_or("Audit")) {
        operations.push(json!({ "op": "add", "path": WHOLE, "value": action }));
    }
    let warns = rule.pointer(WARNS).and_then(Value::as_bool);
    let wanted = match mode {
        PolicyMode::Block => None,
        PolicyMode::Warn => Some(true),
        PolicyMode::Observe => Some(false),
    };
    if let (Some(warns), Some(wanted)) = (warns, wanted)
        && warns != wanted
    {
        operations.push(json!({ "op": "replace", "path": WARNS, "value": wanted }));
    }
    operations
}

/// The namespaces a constraint leaves out.
fn excluded(rule: &Value) -> Vec<String> {
    list(rule, "/spec/match/excludedNamespaces")
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// The change that leaves the namespace of `target` out of a constraint.
fn exclude(rule: &Value, target: &ExceptionFor, reason: &str) -> Result<Change, Code> {
    // Gatekeeper has no exception for one workload.
    if target.workload.is_some() || target.namespace.is_empty() {
        return Err(Code::ProtectedInvalidTarget);
    }
    let mut namespaces = excluded(rule);
    if namespaces
        .iter()
        .any(|own| stands_for(own, &target.namespace))
    {
        return Err(Code::WriteExceptionExists);
    }
    namespaces.push(target.namespace.clone());
    let annotation = format!("{REASON_PREFIX}{}", target.namespace);
    Ok(Change::Merge(json!({
        "metadata": { "annotations": { annotation: reason_kept(reason) } },
        "spec": { "match": { "excludedNamespaces": namespaces } },
    })))
}

/// The change that takes `namespace` back in a constraint.
fn include(rule: &Value, namespace: &str) -> Result<Change, Code> {
    let mut namespaces = excluded(rule);
    let before = namespaces.len();
    namespaces.retain(|own| own != namespace);
    if namespaces.len() == before {
        return Err(Code::WriteExceptionGone);
    }
    let mut body = json!({
        "spec": { "match": { "excludedNamespaces": namespaces } },
    });
    let reason = format!("{REASON_PREFIX}{namespace}");
    if annotation(rule, &reason).is_some() {
        body["metadata"] = json!({ "annotations": { reason: null } });
    }
    Ok(Change::Merge(body))
}
