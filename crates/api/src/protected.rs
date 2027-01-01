//! Protected actions: exec into a container, the delete of one object, the edit of one
//! object, the scale and the restart of one workload, the cordon (or uncordon) and the
//! drain of one Node, and the suspend (or resume) and the trigger of one CronJob; and
//! the requests an operator carries out: the refresh and the sync of one Argo CD
//! Application, the resync of one ExternalSecret, the renewal of one cert-manager
//! Certificate; the rollback of one Deployment, and of one Argo CD Application; the orders
//! of a Rollout of Argo Rollouts; and the
//! upgrade and the roll back of one Helm release, which `helm` does.
//!
//! # What the UI sends and receives
//!
//! 1. The UI sends [`crate::Command::RequestProtectedAction`] with a
//!    [`ProtectedAction`]: `s` (exec, like k9s) on a Pod and one of its containers,
//!    with the language of the UI (for the lines the exec script prints),
//!    "Supprimer…" (⌘⌫) on one object, "Mettre à l'échelle…" on a Deployment, a
//!    StatefulSet or a ReplicaSet (with the replicas typed in its dialog),
//!    "Redémarrer…" on a Deployment, a StatefulSet or a DaemonSet, "Cordonner…" or
//!    "Décordonner…" and "Drainer…" on a Node, "Suspendre…" or "Reprendre…" and
//!    "Déclencher…" on a CronJob, "Actualiser…" and "Synchroniser…" on an Argo CD
//!    Application, "Resynchroniser…" on an ExternalSecret, "Renouveler…" on a
//!    Certificate, "Revenir en arrière…" on a Deployment. An edit is asked with
//!    [`crate::Command::ReviewEdit`] instead, which carries the draft: see
//!    [`crate::edit`] (a `RequestProtectedAction` of an edit is answered with
//!    `protected.invalid_target`).
//! 2. The host answers either [`crate::Event::ConfirmationRequired`] with a
//!    [`ConfirmationRequest`] (the popup: context, namespace, object, action and the
//!    confirmed identity; for a delete, the real kind, the uid and the consequences in
//!    [`ConfirmationRequest::delete`]; for an edit, the real kind, the uid, the
//!    resourceVersion and the changed paths in [`ConfirmationRequest::edit`]; for a
//!    scale, a restart, a cordon, a suspend or a trigger, the real kind, the uid, the
//!    replicas now, the name of the Job a trigger creates and the notes in
//!    [`ConfirmationRequest::write`]), or [`crate::Event::ActionUnavailable`] with the
//!    reason: `protected.invalid_target` and `exec.invalid_argument`, about the object,
//!    stay on the disabled action; the others are said once
//!    (`protected.identity_unconfirmed`, `protected.offline`, `protected.request_stale`,
//!    `exec.kubectl_not_found` with the command to copy, `delete.uid_unknown`,
//!    `protected.uid_unknown`).
//! 3. The user confirms in the popup with its action button ("Supprimer", "Ouvrir le
//!    shell", "Appliquer", "Mettre à l'échelle", "Redémarrer", "Cordonner",
//!    "Décordonner", "Suspendre", "Reprendre", "Déclencher", "Drainer"; "Annuler" has
//!    the focus, so Enter alone never confirms): the
//!    UI sends [`crate::Command::ConfirmProtectedAction`] with the request number, or
//!    [`crate::Command::CancelProtectedAction`]. The host runs the action only if the
//!    request is the pending one and nothing changed since the popup showed it (the
//!    same context and identity; for a delete, an edit, a scale, a restart, a cordon, a
//!    suspend or a trigger the same object and uid), and
//!    if the action may still run. A request that is no longer pending is answered with
//!    [`crate::Event::ConfirmationRejected`] (`protected.request_stale`, the popup
//!    closes). A context, identity or object that changed since the popup showed it
//!    is answered with [`crate::Event::ActionUnavailable`] carrying
//!    `protected.request_stale`, and an action that may no longer run with
//!    [`crate::Event::ActionUnavailable`] and its reason.
//!    An exec has two action buttons: the other one sends [`crate::Command::OpenShell`],
//!    and its shell opens in the panel of the app ([`crate::pod_shell`]), not in a
//!    terminal. [`ConfirmationRequest::exec`] says which of the two can.
//! 4. Then:
//!    - exec in the app: a new shell in the panel, no event (its end is said there);
//!    - exec in a terminal: [`crate::Event::ExecLaunched`] (a terminal opened),
//!      [`crate::Event::ExecCopied`] (no terminal could be opened: the command went to
//!      the clipboard, or must be copied by the UI when `copied` is false),
//!      [`crate::Event::ExecUnavailable`] (`exec.kubectl_not_found`,
//!      `exec.invalid_argument`) or [`crate::Event::ExecFailed`] (`exec.script_failed`,
//!      `exec.launch_failed`);
//!    - send a file: [`crate::Event::FileSending`] (the popup closes); how it goes and how it
//!      ends are in the handle of the files, with the other copies ([`crate::pod_files`]);
//!    - upgrade and roll back a Helm release: [`crate::Event::ReleaseChanging`] (the popup
//!      closes); the last check, how it goes and how it ends are in the handle of the
//!      releases ([`crate::helm_change`]);
//!    - delete: [`crate::Event::DeleteRequested`] (the API server accepted the one
//!      `DELETE`; the object then goes away through the watch, after its finalizers),
//!      or [`crate::Event::DeleteFailed`] (`delete.forbidden` with the `kubectl auth
//!      can-i delete` command, `delete.not_found`, `delete.conflict`: the uid shown is
//!      no longer the object's, `delete.failed`, `delete.no_answer`, a transport code).
//!      A delete sent cannot be cancelled;
//!    - edit: [`crate::Event::EditApplied`] (the API server accepted the one `PATCH`)
//!      or [`crate::Event::EditFailed`] (see [`crate::edit`]). An edit sent cannot be
//!      cancelled;
//!    - scale, restart, cordon and suspend: [`crate::Event::WriteApplied`] (the API
//!      server accepted the one `PATCH`) or [`crate::Event::WriteFailed`] (`scale.*`,
//!      `restart.*`, `cordon.*` or `suspend.*`: `forbidden` with the `kubectl auth can-i
//!      patch` command, `not_found`, `conflict`: the uid shown is no longer the
//!      object's, `invalid` with the causes, `failed`, `no_answer`; `protected.offline`,
//!      a transport code). None can be cancelled once sent;
//!    - trigger: [`crate::Event::WriteApplied`] with the name of the Job created (the
//!      API server accepted its one `POST`) or [`crate::Event::WriteFailed`]
//!      (`trigger.*`, the same reasons; `conflict` also when a Job of that name
//!      exists). It cannot be cancelled once sent;
//!    - refresh, sync, resync and renew: the same two events, with the `write.*` codes.
//!      The API server accepted the request: the operator (Argo CD, External Secrets,
//!      cert-manager) then does the work on its own time, and the list shows it;
//!    - rollback: the same two events and the same `write.*` codes; the Deployment
//!      controller then replaces the Pods;
//!    - drain: the events of an exec ([`crate::Event::ExecLaunched`] and the others),
//!      whose `pod` is the Node and whose `container` is empty: the drain runs
//!      `kubectl drain` in the system terminal, the app sends nothing to the cluster.
//!
//! # The popup of a sync, and the one of a rollback
//!
//! It shows what the Application says now, so the host reads it first: the popup opens at
//! once with [`WriteFacts::sync`] empty (its button cannot be pressed), then a second
//! [`crate::Event::ConfirmationRequired`], with a new number, carries the facts. The
//! popup of a rollback does the same with [`WriteFacts::rollback`]: the version, and what
//! changes in the Pod template ([`crate::rollout`]). The popup of an Application that goes
//! back to a version too, with [`WriteFacts::application`]. The hard
//! refresh and the prune are off when the popup opens; the user turns them on in it with
//! [`crate::Command::ChangeProtectedOption`], answered the same way.
//!
//! The values of a Secret are not a protected action: see [`crate::secret_values`].

use serde::{Deserialize, Serialize};

use crate::application::ApplicationRollback;
use crate::argo_rollout::{ROLLOUTS, RolloutFacts, RolloutOrder};
use crate::compliance::{PolicyFacts, PolicyOrder};
use crate::debug_shell::DebugFacts;
use crate::deletion::FinalizerFacts;
use crate::edit::EditFacts;
use crate::helm::releases;
use crate::key::{Kind, ObjectKey};
use crate::resources::ResourceId;
use crate::rollout::RollbackFacts;

/// The most replicas "Mettre à l'échelle…" accepts: a guard against a typo (the popup
/// still shows the change, "3 → 5", before anything is sent).
pub const MAX_REPLICAS: u32 = 1_000;

/// The API group of the workloads a scale or a restart targets.
const APPS_GROUP: &str = "apps";

/// The plurals of the kinds "Mettre à l'échelle…" targets.
const SCALABLE: [&str; 3] = ["deployments", "statefulsets", "replicasets"];

/// The plurals of the kinds "Redémarrer…" targets.
const RESTARTABLE: [&str; 3] = ["deployments", "statefulsets", "daemonsets"];

/// The options of the `kubectl drain <node>` that "Drainer…" runs in a terminal, after
/// the name of the Node: the Pods of a DaemonSet stay (their controller would put them
/// back), and the Pods with an `emptyDir` volume are evicted (its data is lost).
pub const DRAIN_FLAGS: [&str; 2] = ["--ignore-daemonsets", "--delete-emptydir-data"];

/// The group and the plural of the Nodes ("Cordonner…", "Drainer…").
const NODES: (&str, &str) = ("", "nodes");

/// The group and the plural of the CronJobs ("Suspendre…", "Déclencher…").
const CRON_JOBS: (&str, &str) = ("batch", "cronjobs");

/// The group and the plural of the Argo CD Applications ("Actualiser…",
/// "Synchroniser…").
const APPLICATIONS: (&str, &str) = ("argoproj.io", "applications");

/// The group and the plural of the cert-manager Certificates ("Renouveler…").
const CERTIFICATES: (&str, &str) = ("cert-manager.io", "certificates");

/// The plural of the Deployments ("Revenir en arrière…"), in the group `apps`.
const DEPLOYMENTS: &str = "deployments";

/// Whether `kind` is one of the `apps` kinds of `plurals`.
fn apps_kind(kind: Kind, plurals: &[&str]) -> bool {
    match kind {
        Kind::Resource(id) => plurals
            .iter()
            .any(|plural| id == ResourceId::of(APPS_GROUP, plural)),
        _ => false,
    }
}

/// Whether objects of `kind` can be scaled: a Deployment, a StatefulSet or a ReplicaSet.
pub fn scalable(kind: Kind) -> bool {
    apps_kind(kind, &SCALABLE)
}

/// Whether objects of `kind` can be restarted: a Deployment, a StatefulSet or a
/// DaemonSet.
pub fn restartable(kind: Kind) -> bool {
    apps_kind(kind, &RESTARTABLE)
}

/// Whether `kind` is the Node of the core group: it can be cordoned, uncordoned and
/// drained.
pub fn is_node(kind: Kind) -> bool {
    kind == Kind::Resource(ResourceId::of(NODES.0, NODES.1))
}

/// Whether `kind` is the CronJob of `batch`: it can be suspended, resumed and
/// triggered.
pub fn is_cron_job(kind: Kind) -> bool {
    kind == Kind::Resource(ResourceId::of(CRON_JOBS.0, CRON_JOBS.1))
}

/// Whether `kind` is the Application of Argo CD: it can be refreshed and synced.
pub fn is_application(kind: Kind) -> bool {
    kind == Kind::Resource(ResourceId::of(APPLICATIONS.0, APPLICATIONS.1))
}

/// Whether `kind` is the ExternalSecret of External Secrets: it can be resynced.
pub fn is_external_secret(kind: Kind) -> bool {
    kind == Kind::ExternalSecret
}

/// Whether `kind` is the Deployment: it can be rolled back.
pub fn is_deployment(kind: Kind) -> bool {
    apps_kind(kind, &[DEPLOYMENTS])
}

/// Whether `kind` is the Rollout of Argo Rollouts: it takes the orders of its plugin.
pub fn is_argo_rollout(kind: Kind) -> bool {
    kind == Kind::Resource(ResourceId::of(APPLICATIONS.0, ROLLOUTS))
}

/// Whether `kind` is the ApplicationSet of Argo CD. No action of its own: its detail lists the
/// Applications it made.
pub fn is_application_set(kind: Kind) -> bool {
    kind == Kind::Resource(ResourceId::of(
        APPLICATIONS.0,
        crate::application_set::APPLICATION_SETS,
    ))
}

/// Whether `kind` is the Certificate of cert-manager: it can be renewed.
pub fn is_certificate(kind: Kind) -> bool {
    kind == Kind::Resource(ResourceId::of(CERTIFICATES.0, CERTIFICATES.1))
}

/// A dangerous action of v0.1: it always asks for a confirmation in a popup.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum ProtectedAction {
    /// Edit one object from its YAML tab ("Vérifier…", then "Appliquer"): asked with
    /// [`crate::Command::ReviewEdit`] (it carries the draft), then once confirmed in
    /// the popup, one JSON merge `PATCH` of that object carrying the uid and the
    /// resourceVersion of the object read. See [`crate::edit`].
    Edit {
        /// The object.
        object: ObjectKey,
    },
    /// Delete one object ("Supprimer…", ⌘⌫): once confirmed in the popup, one
    /// `DELETE` of that object on its own path, with `propagationPolicy: Background`
    /// and the uid the popup showed as precondition.
    Delete {
        /// The object.
        object: ObjectKey,
    },
    /// Scale one workload ("Mettre à l'échelle…": a Deployment, a StatefulSet or a
    /// ReplicaSet): once confirmed in the popup, one JSON merge `PATCH` of that object
    /// setting `spec.replicas` to `replicas`, carrying the uid the popup showed.
    Scale {
        /// The workload.
        object: ObjectKey,
        /// The replicas wanted, 0 to [`MAX_REPLICAS`].
        replicas: u32,
    },
    /// Restart the Pods of one workload ("Redémarrer…": a Deployment, a StatefulSet or
    /// a DaemonSet), as `kubectl rollout restart` does: once confirmed in the popup, one
    /// JSON merge `PATCH` of that object setting the
    /// `kubectl.kubernetes.io/restartedAt` annotation of its Pod template to the time
    /// of the host (RFC 3339), carrying the uid the popup showed.
    Restart {
        /// The workload.
        object: ObjectKey,
    },
    /// Cordon one Node ("Cordonner…", `unschedulable` true: no new Pod is placed on it)
    /// or uncordon it ("Décordonner…", false): once confirmed in the popup, one JSON
    /// merge `PATCH` of that Node setting `spec.unschedulable`, carrying the uid the
    /// popup showed.
    Cordon {
        /// The Node.
        object: ObjectKey,
        /// The value of `spec.unschedulable` to set.
        unschedulable: bool,
    },
    /// Suspend one CronJob ("Suspendre…", `suspend` true: no scheduled run starts) or
    /// resume it ("Reprendre…", false): once confirmed in the popup, one JSON merge
    /// `PATCH` of that CronJob setting `spec.suspend`, carrying the uid the popup showed.
    Suspend {
        /// The CronJob.
        object: ObjectKey,
        /// The value of `spec.suspend` to set.
        suspend: bool,
    },
    /// Run one CronJob now ("Déclencher…"), as `kubectl create job --from=cronjob/…`:
    /// once confirmed in the popup, one read of the CronJob (its uid must still be the
    /// one shown), then one `POST` of a Job built from its `spec.jobTemplate`, named as
    /// the popup showed, with an ownerReference to the CronJob.
    Trigger {
        /// The CronJob.
        object: ObjectKey,
    },
    /// Ask Argo CD to compare one Application with its source again ("Actualiser…"), as
    /// `argocd app get --refresh` does: once confirmed in the popup, one JSON merge
    /// `PATCH` of that Application setting its `argocd.argoproj.io/refresh` annotation,
    /// carrying the uid the popup showed. Argo CD removes the annotation when it is done.
    /// Nothing is deployed, unless the Application syncs by itself.
    Refresh {
        /// The Application.
        object: ObjectKey,
        /// Whether Argo CD also throws away the manifests it keeps (`hard`), instead of
        /// only asking whether the source changed (`normal`).
        hard: bool,
    },
    /// Sync one Argo CD Application ("Synchroniser…"), as `argocd app sync` does: once
    /// confirmed in the popup, one read of the Application (its uid must still be the one
    /// shown, no operation may run), then one JSON merge `PATCH` setting its `operation`
    /// field, carrying the uid and the resourceVersion read. Argo CD then deploys the
    /// revision its spec asks for.
    Sync {
        /// The Application.
        object: ObjectKey,
        /// Whether Argo CD also deletes what is no longer in the source. False unless the
        /// user turned it on in the popup.
        prune: bool,
    },
    /// Ask External Secrets to read the provider of one ExternalSecret again
    /// ("Resynchroniser…"): once confirmed in the popup, one JSON merge `PATCH` of that
    /// ExternalSecret setting its `force-sync` annotation to the time of the host (Unix
    /// seconds), carrying the uid the popup showed.
    Resync {
        /// The ExternalSecret.
        object: ObjectKey,
    },
    /// Ask cert-manager to issue one Certificate again now ("Renouveler…"), as `cmctl
    /// renew` does: once confirmed in the popup, one read of the Certificate (its uid must
    /// still be the one shown), then one `PUT` of its `/status` with the `Issuing`
    /// condition set.
    Renew {
        /// The Certificate.
        object: ObjectKey,
    },
    /// Roll one Deployment back to a version it keeps ("Revenir en arrière…", "Revenir à
    /// cette version…"), as `kubectl rollout undo` does: once confirmed in the popup, one
    /// read of the Deployment and of its ReplicaSets (the uid, the version and what it
    /// changes must still be the ones shown), then one JSON `PATCH` that puts back the Pod
    /// template of that version, carrying the uid the popup showed.
    Rollback {
        /// The Deployment.
        object: ObjectKey,
        /// The version (`deployment.kubernetes.io/revision`), as `--to-revision`. `None`:
        /// the one before the current one, which [`WriteFacts::rollback`] names.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        revision: Option<u64>,
    },
    /// Take one Argo CD Application back to a version of its history ("Revenir à cette
    /// version…"), as `argocd app rollback` does: once confirmed in the popup, one read of
    /// the Application (the uid, the version in place and the one that comes back must still
    /// be the ones shown, no operation may run, Argo CD must not sync it by itself), then
    /// one JSON `PATCH` setting its `operation` field, carrying the uid and the
    /// resourceVersion read. Argo CD then deploys that version, with its settings of then.
    RollBackApplication {
        /// The Application.
        object: ObjectKey,
        /// The number of the version in the history ([`crate::application`]).
        version: u64,
        /// Whether Argo CD also deletes what is not in that version. False unless the user
        /// turned it on in the popup.
        prune: bool,
    },
    /// Give one order to a Rollout of Argo Rollouts ("Promouvoir…", "Promouvoir jusqu'au
    /// bout…", "Abandonner…", "Réessayer…", "Redémarrer…"), as `kubectl argo rollouts` does:
    /// the popup reads the Rollout and says what happens to the traffic; once confirmed, one
    /// more read, then the JSON merge `PATCH`es of the plugin, on the subresource `status`
    /// (`kd_core::argo_rollout`).
    OrderRollout {
        /// The Rollout.
        object: ObjectKey,
        /// The order.
        order: RolloutOrder,
    },
    /// Change one rule of Kyverno or of Gatekeeper ("Changer le mode", "Faire une
    /// exception…", "Retirer…" of a namespace a constraint leaves out): the popup reads the
    /// rule; once confirmed, one more read, then one request, for the version of the rule
    /// the popup showed (`kd_core::compliance`).
    OrderPolicy {
        /// The rule.
        object: ObjectKey,
        /// The change.
        order: PolicyOrder,
    },
    /// Drain one Node in the system terminal ("Drainer…"), like the shell of `s`: once
    /// confirmed in the popup, `kubectl drain <node> --ignore-daemonsets
    /// --delete-emptydir-data` runs in a terminal, with the context and the kubeconfig
    /// files of the app. The app sends nothing to the cluster itself.
    Drain {
        /// The Node.
        object: ObjectKey,
        /// The language of the lines the drain script prints, as for an exec (empty or
        /// unknown: English).
        #[serde(default)]
        language: String,
    },
    /// Take one finalizer away from an object that is being deleted and does not go
    /// ("Retirer ce finalizer…", [`crate::deletion`]): once confirmed in the popup, one read
    /// of its metadata, then one `PATCH` of its finalizers. Never the one a Namespace keeps
    /// in its spec.
    RemoveFinalizer {
        /// The object.
        object: ObjectKey,
        /// The finalizer, as the object has it.
        finalizer: String,
    },
    /// Delete at once a Pod that is being deleted and whose Node does not answer ("Forcer la
    /// suppression…", [`crate::deletion`]): once confirmed in the popup, one `DELETE` with a
    /// grace period of 0. Kubernetes forgets the Pod without a word from its Node.
    ForceDelete {
        /// The Pod.
        object: ObjectKey,
    },
    /// Send one file of this computer into a container ("Envoyer un fichier…"): once
    /// confirmed in the popup, one `pods/exec` that writes it. The path, the name and the
    /// size are not here: a command and an event are read in more than one place, and a
    /// path of a container is for the screen only. The popup reads them under
    /// `file` from the handle of the files ([`crate::pod_files::SendFacts`]).
    SendFile {
        /// The Pod.
        pod: ObjectKey,
        /// The container.
        container: String,
        /// The number of the file prepared.
        file: crate::pod_files::CopyId,
    },
    /// Upgrade one Helm release ("Mettre à jour…"): once confirmed in the popup, one
    /// `helm upgrade` with the values and the chart that `helm` simulated under `change`.
    /// They are not here, nor what they change: values hold passwords, and an action is read
    /// in more than one place. The popup reads what it says from the handle of the releases
    /// ([`crate::helm_change::ChangeFacts`]).
    UpgradeRelease {
        /// The release.
        release: ObjectKey,
        /// The number of the change prepared.
        change: crate::helm_change::ChangeId,
        /// Whether `helm` puts the revision before back if the upgrade fails. False unless
        /// the user turned it on in the popup.
        revert: bool,
    },
    /// Roll one Helm release back to an older revision ("Revenir en arrière…"): once
    /// confirmed in the popup, one `helm rollback`.
    RollBackRelease {
        /// The release.
        release: ObjectKey,
        /// The number of the change prepared.
        change: crate::helm_change::ChangeId,
        /// The revision that comes back.
        revision: u32,
    },
    /// Open a shell in a container, in the system terminal (`s`).
    Exec {
        /// The Pod.
        pod: ObjectKey,
        /// The container.
        container: String,
        /// Which shell.
        shell: ExecShellChoice,
        /// The language the UI shows when it asks, as a language code (`"en"`, `"fr"`,
        /// `"es"`, `"de"`, `"pt"`): the lines the exec script prints in the terminal
        /// (its header, the "no shell" hint, the prompt before it closes) are in this
        /// language. Empty or unknown (also absent from a JSON form): English. It
        /// changes nothing else: the command, its quoting and the confirmation are the
        /// same in every language.
        #[serde(default)]
        language: String,
    },
}

impl ProtectedAction {
    /// The object the action is about (the Pod, the object to delete, edit, scale,
    /// restart, cordon, drain, suspend or trigger).
    pub fn object(&self) -> &ObjectKey {
        match self {
            ProtectedAction::Exec { pod, .. } | ProtectedAction::SendFile { pod, .. } => pod,
            ProtectedAction::UpgradeRelease { release, .. }
            | ProtectedAction::RollBackRelease { release, .. } => release,
            ProtectedAction::Delete { object }
            | ProtectedAction::Edit { object }
            | ProtectedAction::Scale { object, .. }
            | ProtectedAction::Restart { object }
            | ProtectedAction::Cordon { object, .. }
            | ProtectedAction::Suspend { object, .. }
            | ProtectedAction::Trigger { object }
            | ProtectedAction::Refresh { object, .. }
            | ProtectedAction::Sync { object, .. }
            | ProtectedAction::Resync { object }
            | ProtectedAction::Renew { object }
            | ProtectedAction::Rollback { object, .. }
            | ProtectedAction::RollBackApplication { object, .. }
            | ProtectedAction::RemoveFinalizer { object, .. }
            | ProtectedAction::OrderRollout { object, .. }
            | ProtectedAction::OrderPolicy { object, .. }
            | ProtectedAction::ForceDelete { object }
            | ProtectedAction::Drain { object, .. } => object,
        }
    }

    /// The namespace of that object.
    pub fn namespace(&self) -> Option<&str> {
        self.object().namespace.as_deref()
    }

    /// Whether the action targets the kind it needs (a Pod for an exec, any object but
    /// an owner known by its name only for a delete or an edit, a namespaced
    /// [`scalable`] or [`restartable`] workload for a scale or a restart, a Node with no
    /// namespace for a cordon or a drain, a namespaced CronJob for a suspend or a
    /// trigger, a namespaced Application, ExternalSecret or Certificate for the request
    /// its operator carries out, a namespaced Deployment for a rollback) and has a
    /// non-empty container or object name; a scale
    /// asks for at most
    /// [`MAX_REPLICAS`].
    pub fn has_valid_target(&self) -> bool {
        match self {
            ProtectedAction::Exec { pod, container, .. }
            | ProtectedAction::SendFile { pod, container, .. } => {
                pod.kind == Kind::Pod && pod.namespace.is_some() && !container.is_empty()
            }
            ProtectedAction::UpgradeRelease { release, .. }
            | ProtectedAction::RollBackRelease { release, .. } => {
                release.kind == Kind::Resource(releases())
                    && release.namespace.is_some()
                    && !release.name.is_empty()
            }
            ProtectedAction::Delete { object } | ProtectedAction::Edit { object } => {
                object.kind != Kind::Owner && !object.name.is_empty()
            }
            ProtectedAction::Scale { object, replicas } => {
                scalable(object.kind)
                    && object.namespace.is_some()
                    && !object.name.is_empty()
                    && *replicas <= MAX_REPLICAS
            }
            ProtectedAction::Restart { object } => {
                restartable(object.kind) && object.namespace.is_some() && !object.name.is_empty()
            }
            ProtectedAction::Cordon { object, .. } | ProtectedAction::Drain { object, .. } => {
                is_node(object.kind) && object.namespace.is_none() && !object.name.is_empty()
            }
            ProtectedAction::Suspend { object, .. } | ProtectedAction::Trigger { object } => {
                is_cron_job(object.kind) && object.namespace.is_some() && !object.name.is_empty()
            }
            ProtectedAction::Refresh { object, .. }
            | ProtectedAction::Sync { object, .. }
            | ProtectedAction::RollBackApplication { object, .. } => {
                is_application(object.kind) && object.namespace.is_some() && !object.name.is_empty()
            }
            ProtectedAction::Resync { object } => {
                is_external_secret(object.kind)
                    && object.namespace.is_some()
                    && !object.name.is_empty()
            }
            ProtectedAction::Renew { object } => {
                is_certificate(object.kind) && object.namespace.is_some() && !object.name.is_empty()
            }
            ProtectedAction::Rollback { object, .. } => {
                is_deployment(object.kind) && object.namespace.is_some() && !object.name.is_empty()
            }
            ProtectedAction::OrderRollout { object, .. } => {
                is_argo_rollout(object.kind)
                    && object.namespace.is_some()
                    && !object.name.is_empty()
            }
            // Only the host knows the kinds of rules: a model of Gatekeeper makes new ones.
            ProtectedAction::OrderPolicy { object, .. } => {
                matches!(object.kind, Kind::Resource(_)) && !object.name.is_empty()
            }
            ProtectedAction::RemoveFinalizer { object, finalizer } => {
                object.kind != Kind::Owner && !object.name.is_empty() && !finalizer.is_empty()
            }
            ProtectedAction::ForceDelete { object } => {
                object.kind == Kind::Pod && object.namespace.is_some() && !object.name.is_empty()
            }
        }
    }

    /// The option the popup of the action offers, and whether it is on: the hard refresh
    /// of a refresh, the prune of a sync and of an Application that goes back, the way back
    /// of an upgrade that fails. `None` for the other actions.
    pub fn option(&self) -> Option<bool> {
        match self {
            ProtectedAction::Refresh { hard, .. } => Some(*hard),
            ProtectedAction::Sync { prune, .. }
            | ProtectedAction::RollBackApplication { prune, .. } => Some(*prune),
            ProtectedAction::UpgradeRelease { revert, .. } => Some(*revert),
            _ => None,
        }
    }

    /// The same action with its option set ([`ProtectedAction::option`]); an action that
    /// has none is unchanged.
    #[must_use]
    pub fn with_option(self, on: bool) -> ProtectedAction {
        match self {
            ProtectedAction::Refresh { object, .. } => {
                ProtectedAction::Refresh { object, hard: on }
            }
            ProtectedAction::Sync { object, .. } => ProtectedAction::Sync { object, prune: on },
            ProtectedAction::RollBackApplication {
                object, version, ..
            } => ProtectedAction::RollBackApplication {
                object,
                version,
                prune: on,
            },
            ProtectedAction::UpgradeRelease {
                release, change, ..
            } => ProtectedAction::UpgradeRelease {
                release,
                change,
                revert: on,
            },
            other => other,
        }
    }

    /// Whether the action deletes its object, now or at once: the popup shows what goes with
    /// it ([`ConfirmationRequest::delete`]).
    pub fn is_delete(&self) -> bool {
        matches!(
            self,
            ProtectedAction::Delete { .. } | ProtectedAction::ForceDelete { .. }
        )
    }

    /// Whether the action is a scale, a restart, a cordon, a suspend, a trigger, the
    /// request an operator carries out (refresh, sync, resync, renew), a rollback, a change of
    /// a rule, or a finalizer taken away: one
    /// simple write
    /// of one object whose target the host resolves from what it holds
    /// ([`ConfirmationRequest::write`]).
    pub fn is_write(&self) -> bool {
        matches!(
            self,
            ProtectedAction::Scale { .. }
                | ProtectedAction::Restart { .. }
                | ProtectedAction::Cordon { .. }
                | ProtectedAction::Suspend { .. }
                | ProtectedAction::Trigger { .. }
                | ProtectedAction::Refresh { .. }
                | ProtectedAction::Sync { .. }
                | ProtectedAction::Resync { .. }
                | ProtectedAction::Renew { .. }
                | ProtectedAction::Rollback { .. }
                | ProtectedAction::RollBackApplication { .. }
                | ProtectedAction::RemoveFinalizer { .. }
                | ProtectedAction::OrderRollout { .. }
                | ProtectedAction::OrderPolicy { .. }
        )
    }
}

/// The shell of an exec: `sh` by default, `bash`, or a `kubectl debug` template.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecShellChoice {
    /// The shell of the settings (`sh` when nothing is set).
    #[default]
    Settings,
    /// `sh`.
    Sh,
    /// `bash`.
    Bash,
    /// A debug container beside the one aimed at ([`crate::debug_shell`]): the app adds it.
    /// `kubectl debug` in the terminal of the system when the settings have a template for it,
    /// or while the app is not connected
    /// (`kubectl debug -it <pod> --image=busybox:1.36 --target=<container>`).
    KubectlDebug,
    /// The same with the restricted rights, which only the app does.
    DebugRestricted,
}

/// What the confirmation popup shows: the context, the namespace, the object and the
/// action, and the confirmed identity (for a delete, the real kind, the uid and the
/// consequences too; for an edit, the real kind, the uid, the resourceVersion and the
/// changed paths; for a scale, a restart, a cordon, a suspend or a trigger, the real
/// kind, the uid, the replicas now, the Job a trigger creates and the notes).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfirmationRequest {
    /// Number of the request: send it back in
    /// [`crate::Command::ConfirmProtectedAction`].
    pub request: u64,
    /// The full context name.
    pub context: String,
    /// The namespace of the object.
    pub namespace: Option<String>,
    /// The object (the Pod, the object to delete or edit).
    pub object: ObjectKey,
    /// The action.
    pub action: ProtectedAction,
    /// The user confirmed by SelfSubjectReview (the popup shows it).
    pub identity: String,
    /// What the popup of a delete adds: the real kind name, the uid sent as
    /// precondition, and the consequences. `None` for an exec (its JSON form is
    /// unchanged).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delete: Option<DeleteFacts>,
    /// What the popup of an edit adds: the real kind name, the uid and the
    /// resourceVersion the patch carries, and the changed paths (masked under `data`
    /// and `stringData` of a Secret). `None` for an exec or a delete (their JSON form
    /// is unchanged).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit: Option<EditFacts>,
    /// What the popup of a scale, a restart, a cordon, a suspend, a trigger, a refresh, a
    /// sync, a resync or a renewal adds: the
    /// real kind name, the uid the write carries, the replicas the object asks for now
    /// (a scale: "3 → 5"), the name of the Job a trigger creates, what a sync deploys, and
    /// what may undo the change. `None` for the other actions (their JSON form is
    /// unchanged).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub write: Option<WriteFacts>,
    /// Where the shell of an exec can open. `None` for the other actions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exec: Option<ExecFacts>,
}

/// Where a shell can open: in the app ([`crate::Command::OpenShell`]) or in the terminal of
/// the system ([`crate::Command::ConfirmProtectedAction`]). One of them always can: the
/// host opens no popup otherwise.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecFacts {
    /// The program the shell runs (`sh`, `bash`). `None` for a debug container.
    pub program: Option<String>,
    /// The debug container the app adds. `None` for a shell in the container itself, and for
    /// the `kubectl debug` of the settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub debug: Option<DebugFacts>,
    /// The app is connected to the cluster.
    pub connected: bool,
    /// kubectl was found.
    pub kubectl: bool,
}

impl ExecFacts {
    /// The app can open the shell itself.
    pub fn in_app(&self) -> bool {
        self.connected && (self.program.is_some() || self.debug.is_some())
    }

    /// The terminal of the system can open it.
    pub fn in_terminal(&self) -> bool {
        self.kubectl
    }
}

/// What the popup of a scale, a restart, a cordon, a suspend or a trigger shows besides
/// the common recap. Everything comes from what the app already holds (the name of the
/// Job from the clock of the host): no request is sent to fill it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct WriteFacts {
    /// The real Kubernetes kind name (`Deployment`).
    pub kind_name: String,
    /// The uid the popup showed: a patch carries it, so a newer object of the same
    /// name is never changed (a merge patch has no uid precondition: the API server
    /// refuses the uid as an immutable field, 422 on `metadata.uid`, which the host
    /// reports as the conflict of the action); a trigger checks it on the CronJob it
    /// reads, and its Job names it as owner.
    pub uid: String,
    /// The replicas the object asks for now (`spec.replicas`), for a scale, when the
    /// app holds them (its open detail, the row of its list).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replicas: Option<u32>,
    /// The name of the Job a trigger creates (`<cronjob>-manual-<suffix>`), fixed when
    /// the popup opens: the `POST` sends this name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<String>,
    /// What a sync deploys, read from the Application when the popup opens. `None` for a
    /// sync while that read is awaited (nothing can be confirmed yet), and for the other
    /// actions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sync: Option<SyncFacts>,
    /// What a rollback changes, read from the ReplicaSets of the Deployment when the popup
    /// opens. `None` for a rollback while that read is awaited (nothing can be confirmed
    /// yet), and for the other actions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rollback: Option<Box<RollbackFacts>>,
    /// The version an Application goes back to, and the one in place, read from it when the
    /// popup opens. `None` while that read is awaited (nothing can be confirmed yet), and for
    /// the other actions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub application: Option<Box<ApplicationRollback>>,
    /// The finalizer taken away and what keeps the object after it, read from the object when
    /// the popup opens. `None` while that read is awaited (nothing can be confirmed yet), and
    /// for the other actions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finalizer: Option<FinalizerFacts>,
    /// What an order does to a Rollout, read from it when the popup opens. `None` while that
    /// read is awaited (nothing can be confirmed yet), and for the other actions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rollout: Option<Box<RolloutFacts>>,
    /// What a change of a rule does, read from it when the popup opens. `None` while that
    /// read is awaited (nothing can be confirmed yet), and for the other actions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<Box<PolicyFacts>>,
    /// What may undo the change, in display order (a scale, a suspend or a resume).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<WriteNote>,
}

/// Most resources named in [`SyncFacts::prunable`]; its `more` counts the rest.
pub const SYNC_PRUNE_NAMES: usize = 5;

/// What the sync of an Argo CD Application does, as the Application said it when the popup
/// opened.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SyncFacts {
    /// Its sources, in the order of its spec: one, or several (`spec.sources`).
    pub sources: Vec<SyncSource>,
    /// The first [`SYNC_PRUNE_NAMES`] resources that are no longer in the source
    /// (`ConfigMap payments/old-config`): a sync deletes them only when it prunes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prunable: Vec<String>,
    /// The ones not named.
    #[serde(default)]
    pub more: u32,
}

impl SyncFacts {
    /// How many resources a prune deletes.
    pub fn prunable_count(&self) -> u32 {
        u32::try_from(self.prunable.len())
            .unwrap_or(u32::MAX)
            .saturating_add(self.more)
    }
}

/// One source of an Argo CD Application.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SyncSource {
    /// Its repository (`repoURL`), without the user name or the password an URL can carry.
    pub repository: String,
    /// The revision its spec asks for (`targetRevision`: a branch, a tag, a commit, a
    /// chart version). `None` when it sets none: Argo CD then takes `HEAD`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// The commit (or the chart version) Argo CD compared the cluster with last. A sync
    /// deploys what the target points to when it runs, which can be newer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compared: Option<String>,
}

/// Something the popup of a write warns about: what may set the value back, or why
/// nothing may happen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "note", rename_all = "snake_case")]
pub enum WriteNote {
    /// A HorizontalPodAutoscaler the app holds targets the object: it sets the replicas
    /// itself.
    Autoscaler {
        /// The name of the HorizontalPodAutoscaler.
        name: String,
    },
    /// Argo CD tracks the object (its `argocd.argoproj.io/tracking-id` annotation or
    /// its `argocd.argoproj.io/instance` label): a sync may revert the change.
    ArgoCd {
        /// The Application, when the annotation or the label names it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        application: Option<String>,
    },
    /// The ExternalSecret to resync has no periodic refresh (`refreshInterval: 0`, or a
    /// `refreshPolicy` other than `Periodic`): External Secrets may ignore the request.
    NoPeriodicRefresh,
}

/// What the popup of a delete shows besides the common recap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteFacts {
    /// The real Kubernetes kind name (`Deployment`, `Namespace`), never
    /// [`Kind::as_str`] (which is `Resource` for a generic kind).
    pub kind_name: String,
    /// The uid the popup showed: the `DELETE` carries it as precondition, so a newer
    /// object of the same name is never deleted (the API server answers 409).
    pub uid: String,
    /// What else goes with the object, in display order.
    pub consequences: Vec<DeleteConsequence>,
}

/// One consequence of a delete the popup states plainly, in this display order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "consequence", rename_all = "snake_case")]
pub enum DeleteConsequence {
    /// The Pod is deleted at once, though its Node did not say that it stopped: its
    /// containers may still run there.
    Forced {
        /// The Node.
        node: String,
    },
    /// The object is a core/v1 Namespace: everything in it goes.
    Namespace {
        /// The namespace.
        name: String,
    },
    /// The object is a CustomResourceDefinition: every object of its kind goes.
    Definition {
        /// The kind it defines (the CRD name when the kind is not discovered).
        kind: String,
    },
    /// The object has a controller ownerReference: its owner will probably create a
    /// new one in its place.
    Recreated {
        /// The kind of the controller.
        owner_kind: String,
        /// Its name.
        owner_name: String,
    },
    /// The object owns objects: they are deleted too, in the background.
    Dependents {
        /// How many the app holds, when it knows some; `None` for a controller kind
        /// whose dependents the app does not hold.
        known: Option<u32>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actions_name_their_object_and_check_their_target() {
        let pod = ObjectKey::namespaced(Kind::Pod, "payments", "api-0");
        let exec = ProtectedAction::Exec {
            pod: pod.clone(),
            container: "app".to_string(),
            shell: ExecShellChoice::Settings,
            language: "en".to_string(),
        };
        assert_eq!(exec.object(), &pod);
        assert_eq!(exec.namespace(), Some("payments"));
        assert!(exec.has_valid_target());
        let json = serde_json::to_string(&exec).unwrap_or_default();
        assert!(json.contains(r#""action":"exec""#), "{json}");
        let no_container = ProtectedAction::Exec {
            pod: pod.clone(),
            container: String::new(),
            shell: ExecShellChoice::Settings,
            language: "en".to_string(),
        };
        assert!(!no_container.has_valid_target());
        let wrong = ProtectedAction::Exec {
            pod: ObjectKey::namespaced(Kind::Secret, "payments", "db"),
            container: "app".to_string(),
            shell: ExecShellChoice::Settings,
            language: "en".to_string(),
        };
        assert!(!wrong.has_valid_target());
        // There is no reveal any more: "Afficher les valeurs" is not a protected action.
        let reveal = r#"{"action":"reveal_key","secret":{"kind":"Secret","namespace":"payments","name":"db"},"key":"password"}"#;
        assert!(serde_json::from_str::<ProtectedAction>(reveal).is_err());
        let namespace = ObjectKey::cluster(
            Kind::Resource(crate::ResourceId::of("", "namespaces")),
            "payments",
        );
        let delete = ProtectedAction::Delete {
            object: namespace.clone(),
        };
        assert_eq!(delete.object(), &namespace);
        assert_eq!(delete.namespace(), None);
        assert!(delete.has_valid_target());
        let json = serde_json::to_string(&delete).unwrap_or_default();
        assert!(json.contains(r#""action":"delete""#), "{json}");
        for invalid in [
            ObjectKey::namespaced(Kind::Owner, "payments", "api-7d9f8b6c5"),
            ObjectKey::namespaced(Kind::Pod, "payments", ""),
        ] {
            assert!(
                !ProtectedAction::Delete {
                    object: invalid.clone()
                }
                .has_valid_target(),
                "an owner known by its name only, or no name"
            );
            assert!(
                !ProtectedAction::Edit { object: invalid }.has_valid_target(),
                "an owner known by its name only, or no name"
            );
        }
        let deployment = ObjectKey::namespaced(
            Kind::Resource(crate::ResourceId::of("apps", "deployments")),
            "payments",
            "api",
        );
        let edit = ProtectedAction::Edit {
            object: deployment.clone(),
        };
        assert_eq!(edit.object(), &deployment);
        assert_eq!(edit.namespace(), Some("payments"));
        assert!(edit.has_valid_target());
        let json = serde_json::to_string(&edit).unwrap_or_default();
        assert!(json.contains(r#""action":"edit""#), "{json}");
    }

    #[test]
    fn scale_and_restart_target_their_workload_kinds_only() {
        let apps = |plural: &str, name: &str| {
            ObjectKey::namespaced(
                Kind::Resource(ResourceId::of("apps", plural)),
                "payments",
                name,
            )
        };
        let deployment = apps("deployments", "api");
        let scale = ProtectedAction::Scale {
            object: deployment.clone(),
            replicas: 5,
        };
        assert_eq!(scale.object(), &deployment);
        assert!(scale.has_valid_target() && scale.is_write());
        let json = serde_json::to_string(&scale).unwrap_or_default();
        assert_eq!(
            json,
            format!(
                r#"{{"action":"scale","object":{},"replicas":5}}"#,
                serde_json::to_string(&deployment).unwrap_or_default()
            )
        );
        assert_eq!(
            serde_json::from_str::<ProtectedAction>(&json).ok(),
            Some(scale)
        );
        let restart = ProtectedAction::Restart {
            object: deployment.clone(),
        };
        assert!(restart.has_valid_target() && restart.is_write());
        let json = serde_json::to_string(&restart).unwrap_or_default();
        assert!(json.contains(r#""action":"restart""#), "{json}");
        assert!(!ProtectedAction::Delete { object: deployment }.is_write());

        // Scale: Deployment, StatefulSet, ReplicaSet; 0 to MAX_REPLICAS.
        for (plural, scales, restarts) in [
            ("deployments", true, true),
            ("statefulsets", true, true),
            ("replicasets", true, false),
            ("daemonsets", false, true),
            ("controllerrevisions", false, false),
        ] {
            let object = apps(plural, "web");
            assert_eq!(scalable(object.kind), scales, "{plural}");
            assert_eq!(restartable(object.kind), restarts, "{plural}");
            for replicas in [0, MAX_REPLICAS] {
                let action = ProtectedAction::Scale {
                    object: object.clone(),
                    replicas,
                };
                assert_eq!(action.has_valid_target(), scales, "{plural} {replicas}");
            }
            assert_eq!(
                ProtectedAction::Restart { object }.has_valid_target(),
                restarts,
                "{plural}"
            );
        }
        let too_many = ProtectedAction::Scale {
            object: apps("deployments", "api"),
            replicas: MAX_REPLICAS + 1,
        };
        assert!(!too_many.has_valid_target());
        // Another group with the same plural, an engine kind, no name, no namespace.
        for object in [
            ObjectKey::namespaced(
                Kind::Resource(ResourceId::of("example.com", "deployments")),
                "payments",
                "api",
            ),
            ObjectKey::namespaced(Kind::Pod, "payments", "api-0"),
            apps("deployments", ""),
            ObjectKey::cluster(Kind::Resource(ResourceId::of("apps", "deployments")), "api"),
        ] {
            assert!(
                !ProtectedAction::Scale {
                    object: object.clone(),
                    replicas: 1,
                }
                .has_valid_target(),
                "{object:?}"
            );
            assert!(
                !ProtectedAction::Restart {
                    object: object.clone()
                }
                .has_valid_target(),
                "{object:?}"
            );
        }
    }

    #[test]
    fn a_rollback_targets_a_deployment_only() {
        let apps = |plural: &str| Kind::Resource(ResourceId::of("apps", plural));
        let rollback = |object: ObjectKey| ProtectedAction::Rollback {
            object,
            revision: Some(3),
        };
        let deployment = ObjectKey::namespaced(apps("deployments"), "payments", "api");
        let action = rollback(deployment.clone());
        assert!(is_deployment(deployment.kind) && action.has_valid_target() && action.is_write());
        assert_eq!((action.object(), action.option()), (&deployment, None));
        // No StatefulSet and no DaemonSet: their versions are ControllerRevisions.
        for object in [
            ObjectKey::namespaced(apps("statefulsets"), "payments", "db"),
            ObjectKey::namespaced(apps("daemonsets"), "payments", "agent"),
            ObjectKey::cluster(apps("deployments"), "api"),
            ObjectKey::namespaced(apps("deployments"), "payments", ""),
        ] {
            assert!(!rollback(object.clone()).has_valid_target(), "{object:?}");
        }
    }

    #[test]
    fn the_requests_of_an_operator_target_their_kind_only() {
        let of = |kind: Kind| ObjectKey::namespaced(kind, "payments", "shop");
        let application = of(Kind::Resource(ResourceId::of(
            "argoproj.io",
            "applications",
        )));
        let external_secret = of(Kind::ExternalSecret);
        let certificate = of(Kind::Resource(ResourceId::of(
            "cert-manager.io",
            "certificates",
        )));
        let refresh = |object: &ObjectKey| ProtectedAction::Refresh {
            object: object.clone(),
            hard: false,
        };
        let sync = |object: &ObjectKey| ProtectedAction::Sync {
            object: object.clone(),
            prune: false,
        };
        let resync = |object: &ObjectKey| ProtectedAction::Resync {
            object: object.clone(),
        };
        let renew = |object: &ObjectKey| ProtectedAction::Renew {
            object: object.clone(),
        };
        let objects = [&application, &external_secret, &certificate];
        type Build<'a> = &'a dyn Fn(&ObjectKey) -> ProtectedAction;
        let builds: [(Build<'_>, &ObjectKey); 4] = [
            (&refresh, &application),
            (&sync, &application),
            (&resync, &external_secret),
            (&renew, &certificate),
        ];
        for (build, target) in builds {
            for object in objects {
                let action = build(object);
                assert!(action.is_write() && action.object() == object);
                assert_eq!(action.has_valid_target(), object == target, "{action:?}");
            }
            let action = build(target);
            let json = serde_json::to_string(&action).unwrap_or_default();
            assert_eq!(
                serde_json::from_str::<ProtectedAction>(&json).ok(),
                Some(action),
                "{json}"
            );
            for object in [
                ObjectKey::namespaced(target.kind, "payments", ""),
                ObjectKey::cluster(target.kind, "shop"),
            ] {
                assert!(!build(&object).has_valid_target(), "{object:?}");
            }
        }
        // Only a refresh and a sync have an option; it changes nothing else.
        assert_eq!(refresh(&application).option(), Some(false));
        assert_eq!(
            sync(&application).with_option(true),
            ProtectedAction::Sync {
                object: application.clone(),
                prune: true
            }
        );
        assert_eq!(renew(&certificate).option(), None);
        assert_eq!(renew(&certificate).with_option(true), renew(&certificate));
        let facts = SyncFacts {
            prunable: vec!["ConfigMap payments/old".to_string()],
            more: 2,
            ..SyncFacts::default()
        };
        assert_eq!(facts.prunable_count(), 3);
    }

    #[test]
    fn cordon_drain_suspend_and_trigger_target_their_kinds_only() {
        let node = ObjectKey::cluster(Kind::Resource(ResourceId::of("", "nodes")), "worker-1");
        let cron_job = ObjectKey::namespaced(
            Kind::Resource(ResourceId::of("batch", "cronjobs")),
            "payments",
            "backup",
        );
        assert!(is_node(node.kind) && !is_node(cron_job.kind));
        assert!(is_cron_job(cron_job.kind) && !is_cron_job(node.kind));
        let cordon = ProtectedAction::Cordon {
            object: node.clone(),
            unschedulable: true,
        };
        let drain = ProtectedAction::Drain {
            object: node.clone(),
            language: "fr".to_string(),
        };
        let suspend = ProtectedAction::Suspend {
            object: cron_job.clone(),
            suspend: false,
        };
        let trigger = ProtectedAction::Trigger {
            object: cron_job.clone(),
        };
        for (action, object, write) in [
            (&cordon, &node, true),
            (&drain, &node, false),
            (&suspend, &cron_job, true),
            (&trigger, &cron_job, true),
        ] {
            assert_eq!(action.object(), object);
            assert!(action.has_valid_target(), "{action:?}");
            assert_eq!(action.is_write(), write, "{action:?}");
            let json = serde_json::to_string(action).unwrap_or_default();
            assert_eq!(
                serde_json::from_str::<ProtectedAction>(&json).ok().as_ref(),
                Some(action),
                "{json}"
            );
        }
        assert_eq!(
            serde_json::to_string(&cordon).unwrap_or_default(),
            format!(
                r#"{{"action":"cordon","object":{},"unschedulable":true}}"#,
                serde_json::to_string(&node).unwrap_or_default()
            )
        );
        let json = serde_json::to_string(&suspend).unwrap_or_default();
        assert!(json.contains(r#""action":"suspend""#) && json.contains(r#""suspend":false"#));
        // A drain sent without its language reads as English, as an exec.
        let bare = format!(
            r#"{{"action":"drain","object":{}}}"#,
            serde_json::to_string(&node).unwrap_or_default()
        );
        assert!(matches!(
            serde_json::from_str::<ProtectedAction>(&bare),
            Ok(ProtectedAction::Drain { language, .. }) if language.is_empty()
        ));

        // A Node is cluster-scoped and a CronJob namespaced; another kind, another
        // group or no name is refused.
        let namespaced_node = ObjectKey::namespaced(node.kind, "payments", "worker-1");
        let cluster_cron_job = ObjectKey::cluster(cron_job.kind, "backup");
        let other_group = ObjectKey::namespaced(
            Kind::Resource(ResourceId::of("example.com", "cronjobs")),
            "payments",
            "backup",
        );
        for object in [
            namespaced_node,
            ObjectKey::cluster(node.kind, ""),
            cron_job.clone(),
        ] {
            for action in [
                ProtectedAction::Cordon {
                    object: object.clone(),
                    unschedulable: false,
                },
                ProtectedAction::Drain {
                    object: object.clone(),
                    language: String::new(),
                },
            ] {
                assert!(!action.has_valid_target(), "{action:?}");
            }
        }
        for object in [
            cluster_cron_job,
            other_group,
            ObjectKey::namespaced(cron_job.kind, "payments", ""),
            node,
        ] {
            for action in [
                ProtectedAction::Suspend {
                    object: object.clone(),
                    suspend: true,
                },
                ProtectedAction::Trigger {
                    object: object.clone(),
                },
            ] {
                assert!(!action.has_valid_target(), "{action:?}");
            }
        }
    }
}
