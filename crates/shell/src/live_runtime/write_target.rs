//! What a scale, a restart, a cordon, a suspend or a trigger needs before its popup
//! opens: the kind of the object, its uid, its replicas, the name of the Job of a
//! trigger and the notes of the popup. Private: it reads the generic browser. Nothing
//! here sends a request: every fact is one the app already holds (the name of the Job
//! comes from the clock of the host).
//!
//! - The kind comes from discovery ([`KindHost::kind_of_key`]); an unknown kind, a
//!   kind the action does not apply to (a namespaced workload of `apps` for a scale or
//!   a restart, a Node for a cordon, a namespaced CronJob of `batch` for a suspend or a
//!   trigger), a scope that does not match the key, or a name,
//!   namespace, group, version or plural that cannot go in the path of the request is
//!   `protected.invalid_target`.
//! - The uid comes from the open generic detail (`/metadata/uid`), then the rows of the
//!   running generic tables. Without one the answer is `protected.uid_unknown`: nothing
//!   is sent (its detail reads it).
//! - The replicas shown ("3 → 5") come from the detail (`spec.replicas`), then the row
//!   (`Ready` "2/3" of a Deployment or a StatefulSet, `Desired` of a ReplicaSet).
//! - The notes of a scale: a HorizontalPodAutoscaler row of the namespace whose
//!   `Reference` is the workload, and the Argo CD tracking of the workload (the
//!   `argocd.argoproj.io/tracking-id` annotation of its detail, or the
//!   `argocd.argoproj.io/instance` label of its detail or its row). A suspend or a
//!   resume has the Argo CD note only (a sync may set `spec.suspend` back). A restart
//!   has none (Argo CD does not compare the annotation it sets), nor do a cordon and a
//!   trigger.
//! - The Job of a trigger is named `<cronjob>-manual-<suffix>` from the clock of the
//!   host when the popup opens ([`manual_job_name`]): the popup shows that name and the
//!   `POST` sends it.

use kd_api::codes::param;
use kd_api::protected::{
    ProtectedAction, WriteFacts, WriteNote, is_cron_job, is_node, restartable, scalable,
};
use kd_api::resources::{GenericRow, ResourceId};
use kd_api::{Code, Kind, ObjectKey, Params, UnixMillis};
use kd_core::kinds::RowCells;
use kd_core::trigger::{TriggerRequest, manual_job_name};
use kd_core::workload::{WorkloadChange, WorkloadRequest};
use serde_json::Value;

use crate::kinds::KindHost;

/// The annotation Argo CD sets on what it applies: `<application>:<group>/<kind>:...`.
const ARGO_TRACKING_ID: &str = "argocd.argoproj.io/tracking-id";

/// The label Argo CD sets when it is configured to track with its own label.
const ARGO_INSTANCE_LABEL: &str = "argocd.argoproj.io/instance";

/// The group and plural of the HorizontalPodAutoscalers.
const HPA: (&str, &str) = ("autoscaling", "horizontalpodautoscalers");

/// The object a confirmed scale, restart, cordon or suspend sends its one `PATCH` for
/// (a trigger: the CronJob it reads, then the Job it creates), as the popup showed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WriteTarget {
    /// API group (`apps`).
    pub(crate) group: String,
    /// The preferred version.
    pub(crate) version: String,
    /// The plural name in URLs.
    pub(crate) plural: String,
    /// The namespace of the object; `None` for a Node.
    pub(crate) namespace: Option<String>,
    /// The name of the object.
    pub(crate) name: String,
    /// The Kubernetes kind (`Deployment`), never translated.
    pub(crate) kind_name: String,
    /// The uid the popup showed (in the patch).
    pub(crate) uid: String,
    /// The replicas the workload asks for now, when the app holds them (a scale).
    pub(crate) replicas: Option<u32>,
    /// The name of the Job a trigger creates.
    pub(crate) job: Option<String>,
    /// The notes of the popup.
    pub(crate) notes: Vec<WriteNote>,
}

impl WriteTarget {
    /// The one `PATCH` of this target with `change`, and the uid the popup showed.
    pub(crate) fn request(&self, change: WorkloadChange) -> WorkloadRequest {
        WorkloadRequest {
            group: self.group.clone(),
            version: self.version.clone(),
            plural: self.plural.clone(),
            namespace: self.namespace.clone(),
            name: self.name.clone(),
            uid: self.uid.clone(),
            kind_name: self.kind_name.clone(),
            change,
        }
    }

    /// The read of the CronJob and the `POST` of the Job of a trigger, with the uid
    /// and the name of the Job the popup showed; `None` for another target.
    pub(crate) fn trigger_request(&self) -> Option<TriggerRequest> {
        Some(TriggerRequest {
            namespace: self.namespace.clone()?,
            cron_job: self.name.clone(),
            uid: self.uid.clone(),
            job: self.job.clone()?,
        })
    }

    /// What the popup shows.
    pub(crate) fn facts(&self) -> WriteFacts {
        WriteFacts {
            kind_name: self.kind_name.clone(),
            uid: self.uid.clone(),
            replicas: self.replicas,
            job: self.job.clone(),
            notes: self.notes.clone(),
        }
    }
}

/// The target of the scale, the restart, the cordon, the suspend or the trigger
/// `action`, or why there is none (a code and its params); `now` names the Job of a
/// trigger. Any other action has none (`protected.invalid_target`).
pub(crate) fn resolve(
    kinds: &KindHost,
    action: &ProtectedAction,
    now: UnixMillis,
) -> Result<WriteTarget, (Code, Params)> {
    let object = action.object();
    let (applies, namespaced) = match action {
        ProtectedAction::Scale { .. } => (scalable(object.kind), true),
        ProtectedAction::Restart { .. } => (restartable(object.kind), true),
        ProtectedAction::Cordon { .. } => (is_node(object.kind), false),
        ProtectedAction::Suspend { .. } | ProtectedAction::Trigger { .. } => {
            (is_cron_job(object.kind), true)
        }
        _ => (false, false),
    };
    let kind = kinds.kind_of_key(object).filter(|kind| {
        applies && kind.namespaced == namespaced && object.namespace.is_some() == namespaced
    });
    let Some(kind) = kind else {
        return Err((
            Code::ProtectedInvalidTarget,
            params(object.kind.as_str(), object),
        ));
    };
    let mut target = WriteTarget {
        group: kind.group.clone(),
        version: kind.version.clone(),
        plural: kind.plural.clone(),
        namespace: object.namespace.clone(),
        name: object.name.clone(),
        kind_name: kind.name.clone(),
        uid: String::new(),
        replicas: None,
        job: matches!(action, ProtectedAction::Trigger { .. })
            .then(|| manual_job_name(&object.name, now)),
        notes: Vec::new(),
    };
    // A name or a namespace that cannot go in the path is refused before the popup
    // opens, not after its confirmation (a trigger: the paths of its read and its Job).
    let path_fits = target
        .request(WorkloadChange::Scale { replicas: 0 })
        .build()
        .is_some()
        && (target.job.is_none()
            || target
                .trigger_request()
                .and_then(|request| request.read())
                .is_some());
    if !path_fits {
        return Err((Code::ProtectedInvalidTarget, params(&kind.name, object)));
    }
    let detail = kinds.detail_object(object);
    let row = kinds.held_rows().find(|(_, row)| &row.key == object);
    let uid = detail
        .and_then(|object| object.pointer("/metadata/uid"))
        .and_then(Value::as_str)
        .filter(|uid| !uid.is_empty())
        .map(str::to_string)
        .or_else(|| {
            row.and_then(|(_, row)| row.uid.clone())
                .filter(|uid| !uid.is_empty())
        });
    let Some(uid) = uid else {
        return Err((Code::ProtectedUidUnknown, params(&kind.name, object)));
    };
    target.uid = uid;
    if matches!(
        action,
        ProtectedAction::Scale { .. } | ProtectedAction::Restart { .. }
    ) {
        target.replicas = detail
            .and_then(|object| object.pointer("/spec/replicas"))
            .and_then(Value::as_u64)
            .or_else(|| row.and_then(|(columns, row)| row_replicas(columns, row)))
            .and_then(|replicas| u32::try_from(replicas).ok());
    }
    match action {
        ProtectedAction::Scale { .. } => {
            target.notes = scale_notes(kinds, &target, detail, row.map(|(_, row)| row));
        }
        ProtectedAction::Suspend { .. } => {
            target.notes = argo_note(detail, row.map(|(_, row)| row))
                .into_iter()
                .collect();
        }
        _ => {}
    }
    Ok(target)
}

/// The replicas a row shows: `Desired` (a ReplicaSet), else the total of `Ready`
/// ("2/3": a Deployment, a StatefulSet).
fn row_replicas(columns: &[kd_api::resources::ColumnDef], row: &GenericRow) -> Option<u64> {
    let cells = RowCells {
        columns,
        cells: &row.cells,
        now: None,
    };
    cells
        .integer("Desired")
        .and_then(|desired| u64::try_from(desired).ok())
        .or_else(|| {
            let (_, total) = cells.text("Ready")?.split_once('/')?;
            total.trim().parse().ok()
        })
}

/// The notes of the popup of a scale: the HPAs held that target the workload, then the
/// Argo CD tracking ([`argo_note`]).
fn scale_notes(
    kinds: &KindHost,
    target: &WriteTarget,
    detail: Option<&Value>,
    row: Option<&GenericRow>,
) -> Vec<WriteNote> {
    let reference = format!("{}/{}", target.kind_name, target.name);
    let hpa = Kind::Resource(ResourceId::of(HPA.0, HPA.1));
    let mut autoscalers: Vec<String> = kinds
        .held_rows()
        .filter(|(_, row)| {
            row.key.kind == hpa && row.key.namespace.as_deref() == target.namespace.as_deref()
        })
        .filter(|(columns, row)| {
            let cells = RowCells {
                columns,
                cells: &row.cells,
                now: None,
            };
            cells.text("Reference") == Some(reference.as_str())
        })
        .map(|(_, row)| row.key.name.clone())
        .collect();
    autoscalers.sort();
    autoscalers.dedup();
    let mut notes: Vec<WriteNote> = autoscalers
        .into_iter()
        .map(|name| WriteNote::Autoscaler { name })
        .collect();
    notes.extend(argo_note(detail, row));
    notes
}

/// The Argo CD tracking of an object: its `argocd.argoproj.io/tracking-id` annotation
/// (the detail), else its `argocd.argoproj.io/instance` label (the detail, the row).
fn argo_note(detail: Option<&Value>, row: Option<&GenericRow>) -> Option<WriteNote> {
    let tracking = detail
        .and_then(|object| object.pointer("/metadata/annotations"))
        .and_then(|annotations| annotations.get(ARGO_TRACKING_ID))
        .and_then(Value::as_str)
        .map(|id| {
            id.split_once(':')
                .map_or(id, |(application, _)| application)
                .to_string()
        });
    let label = detail
        .and_then(|object| object.pointer("/metadata/labels"))
        .and_then(|labels| labels.get(ARGO_INSTANCE_LABEL))
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| {
            row.and_then(|row| {
                row.labels
                    .iter()
                    .find(|(key, _)| key == ARGO_INSTANCE_LABEL)
                    .map(|(_, value)| value.clone())
            })
        });
    tracking.or(label).map(|application| WriteNote::ArgoCd {
        application: Some(application).filter(|application| !application.is_empty()),
    })
}

/// The `kind`, `namespace` and `name` of a refusal.
fn params(kind_name: &str, object: &ObjectKey) -> Params {
    let mut params = Params::from([
        (param::KIND.to_string(), kind_name.to_string()),
        (param::NAME.to_string(), object.name.clone()),
    ]);
    if let Some(namespace) = &object.namespace {
        params.insert(param::NAMESPACE.to_string(), namespace.clone());
    }
    params
}
