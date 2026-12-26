//! The orders of `kubectl argo rollouts`, with the same requests (read in its versions 1.6
//! to 1.8).
//!
//! # Rules
//!
//! - **One `GET`** of the Rollout when the popup opens ([`read_order`]), one more when the
//!   order is confirmed ([`send_order`]): it leaves only if it still does what the popup said.
//!   An abort, a retry and a restart ask only for the same version, since the controller
//!   writes in between: an abort must not be refused because a step ended.
//! - **The changes** are JSON merge `PATCH`es ([`patches`]), on `/status` first. A cluster
//!   whose CRD has no `status` subresource answers 404: the change then goes to the object
//!   itself, as the plugin does.
//!   - promote: `{"status":{"pauseConditions":null}}` in a pause, and `currentStepIndex` plus
//!     one when there is none or when an analysis said neither yes nor no; then
//!     `{"spec":{"paused":false}}` on the object when its spec holds it;
//!   - promote to the end: `{"status":{"promoteFull":true}}`;
//!   - abort: `{"status":{"abort":true}}`; retry: `{"status":{"abort":false}}`;
//!   - restart: `{"spec":{"restartAt":"<RFC 3339>"}}` on the object.
//! - **What is added to them**: a promotion carries the `resourceVersion` read, so that it
//!   never promotes a version, or a step, the popup did not show (409). A change of the spec
//!   carries the uid.
//! - **Nothing is sent** when the Rollout is being deleted, when no version comes, when the
//!   order would do nothing, and when Argo CD would undo it: a promotion that sets
//!   `spec.paused`, which the manifest holds, of an Application that heals itself.

use http::Method;
use kd_api::argo_rollout::{RolloutFacts, RolloutOrder, StepChange, StepKind};
use kd_api::codes::param;
use kd_api::{Code, UnixMillis};
use serde_json::{Value, json};

use super::{
    Place, annotation, array, first_pause, is_blue_green, is_true, number, revision, text,
    weight_at,
};
use crate::application::syncs_by_itself;
use crate::confirmed::{
    MERGE_PATCH_MEDIA_TYPE, Refused, WriteObject, WriteStep, json_request, read_json, read_object,
    send_change,
};
use crate::live::ApiTransport;
use crate::rollout::{argo_cd, percent_encode};
use crate::workload::restart_time;

/// The most bytes of the Applications read by name.
const MAX_APPLICATIONS_BYTES: usize = 32 * 1024 * 1024;

/// What `kubectl` applied last, whole: Argo CD writes it too unless told otherwise.
const LAST_APPLIED: &str = "kubectl.kubernetes.io/last-applied-configuration";

/// The changes of one order.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Patches {
    /// The one of `/status`.
    pub status: Option<Value>,
    /// The one of the object, after it.
    pub spec: Option<Value>,
    /// The one of the object when `/status` does not exist: it stands for both.
    pub whole: Option<Value>,
}

/// Why a confirmed order did not go through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrderRefused {
    /// The refusal.
    pub refused: Refused,
    /// The request refused was the change of the subresource `status`: its right is another
    /// one than the right of the object.
    pub on_status: bool,
}

impl From<Refused> for OrderRefused {
    fn from(refused: Refused) -> Self {
        Self {
            refused,
            on_status: false,
        }
    }
}

/// Reads what `order` does to the Rollout `object`, for its popup.
pub async fn read_order(
    transport: &dyn ApiTransport,
    object: &WriteObject,
    order: RolloutOrder,
) -> Result<RolloutFacts, Refused> {
    let rollout = read_object(transport, object).await?;
    checked(transport, object, &rollout, order).await
}

/// Sends `order`, confirmed on what the popup `shown`: the HTTP status of the last accepted
/// change. `at` is the time of the host, for a restart.
pub async fn send_order(
    transport: &dyn ApiTransport,
    object: &WriteObject,
    order: RolloutOrder,
    shown: &RolloutFacts,
    at: UnixMillis,
) -> Result<u16, OrderRefused> {
    let rollout = read_object(transport, object).await?;
    let facts = checked(transport, object, &rollout, order).await?;
    let same = match order {
        RolloutOrder::Promote | RolloutOrder::PromoteFull => facts == *shown,
        RolloutOrder::Abort | RolloutOrder::Retry => facts.hash == shown.hash,
        RolloutOrder::Restart => true,
    };
    if !same {
        return Err(refused(object, Code::WriteConflict).into());
    }
    let patches = patches(&rollout, order, at)
        .ok_or_else(|| refused(object, Code::ProtectedInvalidTarget))?;
    let path = object
        .path()
        .ok_or_else(|| refused(object, Code::ProtectedInvalidTarget))?;
    let send = async |path: &str, body: &Value| {
        let request = json_request(Method::PATCH, path, MERGE_PATCH_MEDIA_TYPE, body)
            .ok_or_else(|| refused(object, Code::ProtectedInvalidTarget))?;
        send_change(transport, object, request).await
    };
    let mut answer = None;
    let mut spec = patches.spec;
    if let Some(status) = &patches.status {
        answer = Some(match send(&format!("{path}/status"), status).await {
            // No such subresource: one change of the object does it all.
            Err(gone) if gone.code == Code::WriteNotFound => {
                spec = None;
                send(&path, patches.whole.as_ref().unwrap_or(status)).await?
            }
            sent => sent.map_err(|refused| OrderRefused {
                refused,
                on_status: true,
            })?,
        });
    }
    if let Some(spec) = &spec {
        answer = Some(send(&path, spec).await?);
    }
    answer.ok_or_else(|| refused(object, Code::WriteRolloutNoStep).into())
}

fn refused(object: &WriteObject, code: Code) -> Refused {
    Refused::of(object, code, WriteStep::Read)
}

/// The changes of `order` for `rollout` (as read); `None` when the time of a restart is out of
/// range.
pub fn patches(rollout: &Value, order: RolloutOrder, at: UnixMillis) -> Option<Patches> {
    let metadata = |name: &str| rollout.pointer(&format!("/metadata/{name}")).cloned();
    let guarded = |mut body: Value, name: &str| {
        if let Some(value) = metadata(name) {
            body["metadata"] = json!({ name: value });
        }
        body
    };
    let status = |body: Value| Patches {
        status: Some(body),
        ..Patches::default()
    };
    Some(match order {
        RolloutOrder::Promote => {
            let held = is_true(rollout.pointer("/spec/paused"));
            Patches {
                // The object as a whole always leaves its pause, as the plugin does.
                whole: promotion(rollout, false).map(|changes| {
                    guarded(
                        json!({ "spec": { "paused": false }, "status": changes }),
                        "resourceVersion",
                    )
                }),
                status: promotion(rollout, held)
                    .map(|changes| guarded(json!({ "status": changes }), "resourceVersion")),
                spec: held.then(|| guarded(json!({ "spec": { "paused": false } }), "uid")),
            }
        }
        RolloutOrder::PromoteFull => status(guarded(
            json!({ "status": { "promoteFull": true } }),
            "resourceVersion",
        )),
        RolloutOrder::Abort => status(json!({ "status": { "abort": true } })),
        RolloutOrder::Retry => status(json!({ "status": { "abort": false } })),
        RolloutOrder::Restart => Patches {
            spec: Some(guarded(
                json!({ "spec": { "restartAt": restart_time(at)? } }),
                "uid",
            )),
            ..Patches::default()
        },
    })
}

/// What a promotion changes in the `status`; `None` when there is nothing to change. `held`: its
/// spec holds it too, and is changed after the status.
fn promotion(rollout: &Value, held: bool) -> Option<Value> {
    let place = Place::of(rollout);
    let index = number(rollout, "/status/currentStepIndex").unwrap_or(0);
    let next = index.saturating_add(1);
    let count = u32::try_from(place.steps.len()).unwrap_or(u32::MAX);
    let pause = first_pause(rollout);
    let paused = pause.is_some();
    let undecided = place.canary
        && text(
            rollout,
            "/status/canary/currentStepAnalysisRunStatus/status",
        )
        .as_deref()
            == Some("Inconclusive");
    // The controller can look between the two changes. Still held, it forgets that it had
    // paused, then begins the same pause again: the step is passed, not only its pause.
    let held_at_a_step = held
        && place.canary
        && pause.and_then(|pause| text(pause, "/reason")).as_deref() == Some("CanaryPauseStep");
    let passes = undecided || held_at_a_step;
    if passes && paused && is_true(rollout.pointer("/status/controllerPause")) {
        return Some(json!({
            "pauseConditions": null,
            "controllerPause": false,
            "currentStepIndex": next.min(count),
        }));
    }
    if paused {
        return Some(json!({ "pauseConditions": null }));
    }
    (place.canary && index < count)
        .then(|| json!({ "pauseConditions": null, "currentStepIndex": next }))
}

/// What `order` does to `rollout`, or why it cannot be done.
async fn checked(
    transport: &dyn ApiTransport,
    object: &WriteObject,
    rollout: &Value,
    order: RolloutOrder,
) -> Result<RolloutFacts, Refused> {
    let place = Place::of(rollout);
    if rollout
        .pointer("/metadata/deletionTimestamp")
        .is_some_and(|at| !at.is_null())
    {
        return Err(refused(object, Code::WriteBeingDeleted));
    }
    let held = is_true(rollout.pointer("/spec/paused"));
    let no = |code: Code| Err(refused(object, code));
    match order {
        RolloutOrder::Promote => {
            if place.aborted {
                return no(Code::WriteRolloutAborted);
            }
            if !place.in_progress && !held {
                return no(Code::WriteRolloutIdle);
            }
            if promotion(rollout, held).is_none() && !held {
                return no(Code::WriteRolloutNoStep);
            }
            if held && let Some(application) = undone_by(transport, object, rollout).await {
                let mut refused = refused(object, Code::WriteRolloutUndone);
                refused
                    .params
                    .insert(param::APPLICATION.to_string(), application);
                return Err(refused);
            }
        }
        RolloutOrder::PromoteFull if !place.in_progress => return no(Code::WriteRolloutIdle),
        RolloutOrder::PromoteFull if held => return no(Code::WriteRolloutHeld),
        RolloutOrder::Abort if place.aborted => return no(Code::WriteRolloutAborted),
        RolloutOrder::Abort if !place.in_progress => return no(Code::WriteRolloutIdle),
        RolloutOrder::Retry if !place.aborted => return no(Code::WriteRolloutNotAborted),
        RolloutOrder::Restart if pods(rollout) == 0 => return no(Code::WriteRolloutNoPods),
        _ => {}
    }
    Ok(facts(rollout, &place, order))
}

/// The Pods `rollout` asks for: one when its spec does not say.
fn pods(rollout: &Value) -> u32 {
    number(rollout, "/spec/replicas").unwrap_or(1)
}

/// What the popup of `order` says.
fn facts(rollout: &Value, place: &Place, order: RolloutOrder) -> RolloutFacts {
    let count = u32::try_from(place.steps.len()).unwrap_or(u32::MAX);
    let mut facts = RolloutFacts {
        hash: place.current.clone(),
        revision: revision(rollout),
        canary: place.canary,
        by_pods: place.canary && place.router.is_none(),
        max_weight: place.max_weight,
        switched: place.in_progress
            && text(rollout, "/status/blueGreen/activeSelector").as_deref()
                == Some(place.current.as_str()),
        pods: pods(rollout),
        ..RolloutFacts::default()
    };
    // The step it goes to, from 0; the count when all of them are then done.
    let goes_to = match order {
        RolloutOrder::Promote if place.in_progress => Some(place.done.saturating_add(1).min(count)),
        RolloutOrder::PromoteFull => Some(count),
        RolloutOrder::Retry => Some(0),
        _ => None,
    };
    if place.canary {
        facts.weight = match (order, goes_to) {
            (RolloutOrder::Abort, _) => Some((place.wanted, 0)),
            (_, Some(to)) => Some((place.wanted, weight_at(&place.steps, to, place.max_weight))),
            _ => None,
        };
        if count > 0
            && let Some(to) = goes_to
        {
            facts.step = Some(StepChange {
                from: (!place.aborted && place.done < count).then(|| place.done + 1),
                to: (to < count).then(|| to + 1),
                count,
            });
            facts.stops_at = (to..count).find_map(|index| {
                let step = place.steps.get(usize::try_from(index).ok()?)?;
                matches!(step.kind, StepKind::Pause { seconds: None }).then(|| index + 1)
            });
        }
    }
    if order == RolloutOrder::PromoteFull {
        let left = usize::try_from(place.done).unwrap_or(usize::MAX);
        let blue_green = "/spec/strategy/blueGreen";
        facts.skips_analyses = place
            .steps
            .iter()
            .skip(left)
            .any(|step| matches!(step.kind, StepKind::Analysis { .. }))
            || rollout.pointer("/spec/strategy/canary/analysis").is_some()
            || (is_blue_green(rollout)
                && rollout
                    .pointer(&format!("{blue_green}/prePromotionAnalysis"))
                    .is_some());
    }
    if order == RolloutOrder::Restart {
        let strategy = if place.canary { "canary" } else { "blueGreen" };
        facts.at_a_time = rollout
            .pointer(&format!("/spec/strategy/{strategy}/maxUnavailable"))
            .and_then(|most| match most {
                Value::Number(most) => Some(most.to_string()),
                other => crate::operate::shown(Some(other)),
            });
    }
    facts
}

/// The Application that would set `spec.paused` again: the manifest of `rollout` holds it, and
/// an Application that has the Rollout heals itself. `None` too when nobody may read the
/// Applications: the cluster then has the last word.
async fn undone_by(
    transport: &dyn ApiTransport,
    object: &WriteObject,
    rollout: &Value,
) -> Option<String> {
    let tracked = argo_cd(rollout)?.application?;
    if !manifest_pauses(rollout) {
        return None;
    }
    // An Application outside the namespace of Argo CD is written `<namespace>_<name>`.
    let (namespace, name) = match tracked.split_once('_') {
        Some((namespace, name)) => (Some(namespace), name),
        None => (None, tracked.as_str()),
    };
    let path = format!(
        "/apis/{}/{}/applications?fieldSelector={}&limit=20",
        object.group,
        object.version,
        percent_encode(&format!("metadata.name={name}"))
    );
    let page = read_json(transport, object, &path, MAX_APPLICATIONS_BYTES)
        .await
        .ok()?;
    array(&page, "/items")
        .filter(|application| {
            namespace.is_none_or(|wanted| {
                text(application, "/metadata/namespace").as_deref() == Some(wanted)
            })
        })
        .filter(|application| {
            array(application, "/status/resources").any(|held| {
                text(held, "/kind").as_deref() == Some(object.kind_name.as_str())
                    && text(held, "/name").as_deref() == Some(object.name.as_str())
                    && text(held, "/namespace") == object.namespace
            })
        })
        .any(|application| {
            syncs_by_itself(application)
                && is_true(application.pointer("/spec/syncPolicy/automated/selfHeal"))
        })
        .then(|| name.to_string())
}

/// Whether the manifest applied last holds `paused: true`: Argo CD only puts back what the
/// manifest says.
fn manifest_pauses(rollout: &Value) -> bool {
    if let Some(applied) = annotation(rollout, LAST_APPLIED)
        && let Ok(applied) = serde_json::from_str::<Value>(applied)
    {
        return is_true(applied.pointer("/spec/paused"));
    }
    array(rollout, "/metadata/managedFields").any(|entry| {
        entry
            .get("manager")
            .and_then(Value::as_str)
            .is_some_and(|manager| manager.starts_with("argocd"))
            && entry.pointer("/fieldsV1/f:spec/f:paused").is_some()
    })
}
