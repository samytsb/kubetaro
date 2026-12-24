//! Group actions: one protected action on every checked row of a list (V10, L8).
//!
//! A mistake on a group is a mistake many times over, so the rules are the ones of one
//! object ([`crate::protected`]), not lighter ones:
//! - the UI asks with [`crate::Command::RequestGroupAction`] and names a table, never a
//!   list of objects: the host acts on the set it holds, and shows it before it sends;
//! - [`GroupConfirmation`] holds every object with the uid its request will carry. Its
//!   button sends exactly these ones: nothing is resolved again after the popup;
//! - each object gets the request of the single action ([`GroupAction::on`]). There is no
//!   request on a collection anywhere;
//! - [`GroupReport`] accounts for every object: accepted, refused, or not sent.
//!
//! The assistant has no part in it: it never proposes, prepares or sends a group action.

use serde::{Deserialize, Serialize};

use crate::codes::{Code, Params};
use crate::edit::EditCause;
use crate::key::{Kind, ObjectKey};
use crate::protected::{
    ProtectedAction, is_application, is_cron_job, is_external_secret, is_node, restartable,
    scalable,
};
use crate::view::TableId;

/// Most objects in one group. Above it, no popup opens (`group.too_many`): a list that
/// long is not read before the button is pressed.
pub const MAX_GROUP_OBJECTS: usize = 1_000;

/// Most requests of a group in flight. It bounds what "Arrêter" cannot take back.
pub const GROUP_IN_FLIGHT: usize = 4;

/// Requests in a row without an answer after which the group stops by itself.
pub const GROUP_NO_ANSWER_LIMIT: u32 = 4;

/// Least time between two [`crate::Event::GroupProgressed`] of a group.
pub const GROUP_PROGRESS_INTERVAL_MS: i64 = 200;

/// An action on every checked row of a table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum GroupAction {
    /// Deletes each object.
    Delete,
    /// Sets the same `spec.replicas` on each workload.
    Scale {
        /// The new count, at most [`crate::protected::MAX_REPLICAS`].
        replicas: u32,
    },
    /// Restarts the rollout of each workload.
    Restart,
    /// Cordons or uncordons each Node.
    Cordon {
        /// `true` cordons, `false` uncordons.
        unschedulable: bool,
    },
    /// Suspends or resumes each CronJob.
    Suspend {
        /// `true` suspends, `false` resumes.
        suspend: bool,
    },
    /// Creates a Job from each CronJob.
    Trigger,
    /// Asks Argo CD to compare each Application with its source again.
    Refresh {
        /// Whether it also throws away the manifests it keeps.
        hard: bool,
    },
    /// Syncs each Argo CD Application, at the revision its own spec asks for.
    Sync {
        /// Whether Argo CD also deletes what is no longer in the source.
        prune: bool,
    },
    /// Asks External Secrets to read the provider of each ExternalSecret again.
    Resync,
}

impl GroupAction {
    /// The single action this group sends for one object.
    pub fn on(self, object: ObjectKey) -> ProtectedAction {
        match self {
            GroupAction::Delete => ProtectedAction::Delete { object },
            GroupAction::Scale { replicas } => ProtectedAction::Scale { object, replicas },
            GroupAction::Restart => ProtectedAction::Restart { object },
            GroupAction::Cordon { unschedulable } => ProtectedAction::Cordon {
                object,
                unschedulable,
            },
            GroupAction::Suspend { suspend } => ProtectedAction::Suspend { object, suspend },
            GroupAction::Trigger => ProtectedAction::Trigger { object },
            GroupAction::Refresh { hard } => ProtectedAction::Refresh { object, hard },
            GroupAction::Sync { prune } => ProtectedAction::Sync { object, prune },
            GroupAction::Resync => ProtectedAction::Resync { object },
        }
    }

    /// Whether the kind can be in this group: the rules of the single actions. Every kind
    /// can be deleted.
    pub fn applies_to(self, kind: &Kind) -> bool {
        match self {
            GroupAction::Delete => true,
            GroupAction::Scale { .. } => scalable(*kind),
            GroupAction::Restart => restartable(*kind),
            GroupAction::Cordon { .. } => is_node(*kind),
            GroupAction::Suspend { .. } | GroupAction::Trigger => is_cron_job(*kind),
            GroupAction::Refresh { .. } | GroupAction::Sync { .. } => is_application(*kind),
            GroupAction::Resync => is_external_secret(*kind),
        }
    }

    /// The option its popup offers, and whether it is on, as
    /// [`ProtectedAction::option`].
    pub fn option(self) -> Option<bool> {
        match self {
            GroupAction::Refresh { hard } => Some(hard),
            GroupAction::Sync { prune } => Some(prune),
            _ => None,
        }
    }

    /// The same action with its option set; an action that has none is unchanged.
    #[must_use]
    pub fn with_option(self, on: bool) -> GroupAction {
        match self {
            GroupAction::Refresh { .. } => GroupAction::Refresh { hard: on },
            GroupAction::Sync { .. } => GroupAction::Sync { prune: on },
            other => other,
        }
    }

    /// Whether it writes on the objects or creates one: everything but a delete.
    pub fn is_write(self) -> bool {
        !matches!(self, GroupAction::Delete)
    }

    /// A short stable name, for the logs (`delete`, `uncordon`).
    pub fn name(self) -> &'static str {
        match self {
            GroupAction::Delete => "delete",
            GroupAction::Scale { .. } => "scale",
            GroupAction::Restart => "restart",
            GroupAction::Cordon {
                unschedulable: true,
            } => "cordon",
            GroupAction::Cordon {
                unschedulable: false,
            } => "uncordon",
            GroupAction::Suspend { suspend: true } => "suspend",
            GroupAction::Suspend { suspend: false } => "resume",
            GroupAction::Trigger => "trigger",
            GroupAction::Refresh { hard: false } => "refresh",
            GroupAction::Refresh { hard: true } => "hard refresh",
            GroupAction::Sync { prune: false } => "sync",
            GroupAction::Sync { prune: true } => "sync with prune",
            GroupAction::Resync => "resync",
        }
    }
}

/// One object of a group popup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupObject {
    /// Its namespace, `None` for a cluster-scoped kind.
    pub namespace: Option<String>,
    /// Its name.
    pub name: String,
    /// `metadata.uid`, the precondition of its request.
    pub uid: String,
    /// Scale: the count before, when known.
    pub replicas: Option<u32>,
    /// Trigger: the name of the Job to create.
    pub job: Option<String>,
}

/// How many objects of a group are in one namespace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NamespaceCount {
    /// The namespace.
    pub name: String,
    /// The objects in it.
    pub count: u32,
}

/// How many objects of a group one controller manages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnerCount {
    /// Kubernetes kind of the controller (`ReplicaSet`).
    pub kind: String,
    /// Its name.
    pub name: String,
    /// The objects it manages.
    pub count: u32,
}

/// What the group popup shows, and what its button sends.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupConfirmation {
    /// Number of the request, given back by [`crate::Command::ConfirmGroupAction`].
    pub request: u64,
    /// The table the objects were checked in.
    pub table: TableId,
    /// The action.
    pub action: GroupAction,
    /// The context it runs on.
    pub context: String,
    /// The identity it runs as.
    pub identity: String,
    /// The Kubernetes kind of the objects (`Pod`).
    pub kind_name: String,
    /// What will be sent, in the order of the list, hidden rows last.
    pub objects: Vec<GroupObject>,
    /// Their namespaces, by name. Empty for a cluster-scoped kind.
    pub namespaces: Vec<NamespaceCount>,
    /// The consequences, grouped.
    pub notes: Vec<GroupNote>,
    /// What will not be sent, by reason.
    pub skipped: Vec<GroupReason>,
}

/// Most names in the list of a [`GroupNote`]; its `more` counts the rest.
pub const GROUP_NOTE_NAMES: usize = 5;

/// A consequence, grouped. A list of names holds the first [`GROUP_NOTE_NAMES`], `more`
/// counts the rest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "note", rename_all = "snake_case")]
pub enum GroupNote {
    /// Delete of Namespaces: everything they hold goes too.
    Namespaces {
        /// The Namespaces deleted.
        count: u32,
        /// Their names.
        names: Vec<String>,
        /// The names not listed.
        more: u32,
    },
    /// Delete of CustomResourceDefinitions: every object of these kinds goes too.
    Definitions {
        /// The definitions deleted.
        count: u32,
        /// The kinds they define.
        kinds: Vec<String>,
        /// The kinds not listed.
        more: u32,
    },
    /// Delete of managed objects: their controller will probably make new ones.
    Recreated {
        /// The objects with a known controller.
        objects: u32,
        /// The controllers, the one with the most objects first.
        owners: Vec<OwnerCount>,
        /// The controllers not listed.
        more: u32,
    },
    /// Delete of objects that own others: these go too, in the background.
    Dependents {
        /// The objects of the group that may own others.
        objects: u32,
        /// The dependents the app holds, `None` when it holds none.
        known: Option<u32>,
    },
    /// Scale: a HorizontalPodAutoscaler drives these workloads.
    Autoscalers {
        /// The workloads driven.
        objects: u32,
        /// The HorizontalPodAutoscalers.
        names: Vec<String>,
        /// The ones not listed.
        more: u32,
    },
    /// Argo CD manages these objects: a sync may undo the action.
    ArgoCd {
        /// The objects managed.
        objects: u32,
        /// The applications known.
        applications: Vec<String>,
        /// The ones not listed.
        more: u32,
    },
    /// Resync: these ExternalSecrets have no periodic refresh, so External Secrets may
    /// ignore the request.
    NoPeriodicRefresh {
        /// The objects without one.
        objects: u32,
    },
}

/// The objects refused or skipped for one reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupReason {
    /// Why.
    pub code: Code,
    /// Its parameters, without the name and the namespace when there are several objects.
    pub params: Params,
    /// The objects, in the order of the list.
    pub objects: Vec<ObjectKey>,
    /// The causes the server gave for the first of them.
    pub causes: Vec<EditCause>,
}

/// Where a running group is. Numbers only: no object is named.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupProgress {
    /// [`GroupConfirmation::request`].
    pub request: u64,
    /// The objects of the popup.
    pub total: u32,
    /// The requests accepted.
    pub accepted: u32,
    /// The requests refused or without an answer.
    pub refused: u32,
    /// The requests sent whose answer is awaited.
    pub in_flight: u32,
    /// Nothing more is sent, answers are awaited.
    pub stopping: bool,
}

/// What became of every object of a group. `accepted`, the objects of `refused` and
/// `not_sent` always add up to `total`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupReport {
    /// [`GroupConfirmation::request`].
    pub request: u64,
    /// The table the objects were checked in.
    pub table: TableId,
    /// The action.
    pub action: GroupAction,
    /// The Kubernetes kind of the objects (`Pod`).
    pub kind_name: String,
    /// The objects of the popup.
    pub total: u32,
    /// The requests accepted. An object already gone when its delete arrives counts here.
    pub accepted: u32,
    /// The objects refused, or whose request had no answer (a `*.no_answer` code: the
    /// cluster may have done it), by reason.
    pub refused: Vec<GroupReason>,
    /// The objects no request was sent for, or whose request could not reach the cluster.
    pub not_sent: Vec<ObjectKey>,
    /// Why the group ended.
    pub end: GroupEnd,
}

/// Why a group ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupEnd {
    /// Every object was sent.
    Done,
    /// "Arrêter".
    Stopped,
    /// The connection was lost.
    Disconnected,
    /// The identity or the context is not the one of the popup any more.
    IdentityChanged,
    /// [`GROUP_NO_ANSWER_LIMIT`] requests in a row had no answer.
    NoAnswer,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resources::ResourceId;

    fn kind(group: &str, plural: &str) -> Kind {
        Kind::Resource(ResourceId::of(group, plural))
    }

    #[test]
    fn an_action_takes_the_kinds_of_its_single_action() {
        let deployment = kind("apps", "deployments");
        let daemon_set = kind("apps", "daemonsets");
        let node = kind("", "nodes");
        let cron_job = kind("batch", "cronjobs");
        let scale = GroupAction::Scale { replicas: 2 };
        assert!(scale.applies_to(&deployment) && !scale.applies_to(&daemon_set));
        assert!(GroupAction::Restart.applies_to(&daemon_set));
        assert!(!GroupAction::Restart.applies_to(&Kind::Pod));
        let cordon = GroupAction::Cordon {
            unschedulable: true,
        };
        assert!(cordon.applies_to(&node) && !cordon.applies_to(&cron_job));
        let resume = GroupAction::Suspend { suspend: false };
        assert!(resume.applies_to(&cron_job) && !resume.applies_to(&node));
        assert!(GroupAction::Trigger.applies_to(&cron_job));
        for kind in [Kind::Pod, deployment, node, cron_job] {
            assert!(GroupAction::Delete.applies_to(&kind));
        }
        let application = kind("argoproj.io", "applications");
        for action in [
            GroupAction::Refresh { hard: false },
            GroupAction::Sync { prune: false },
        ] {
            assert!(action.applies_to(&application));
            assert!(!action.applies_to(&kind("argoproj.io", "applicationsets")));
            assert!(!action.applies_to(&Kind::ExternalSecret));
        }
        assert!(GroupAction::Resync.applies_to(&Kind::ExternalSecret));
        assert!(!GroupAction::Resync.applies_to(&application));
    }

    #[test]
    fn the_option_of_a_group_is_the_one_of_its_single_action() {
        let object = ObjectKey::namespaced(kind("argoproj.io", "applications"), "argocd", "shop");
        for action in [
            GroupAction::Refresh { hard: false },
            GroupAction::Sync { prune: false },
        ] {
            assert_eq!(action.option(), Some(false));
            let on = action.with_option(true);
            assert_eq!(on.option(), Some(true));
            assert_eq!(
                on.on(object.clone()),
                action.on(object.clone()).with_option(true)
            );
            assert_ne!(on.name(), action.name());
        }
        assert_eq!(GroupAction::Resync.option(), None);
        assert_eq!(GroupAction::Resync.with_option(true), GroupAction::Resync);
    }

    #[test]
    fn each_object_gets_the_single_action() {
        let object = ObjectKey::namespaced(Kind::Pod, "api", "api-1");
        let action = GroupAction::Delete.on(object.clone());
        assert_eq!(
            action,
            ProtectedAction::Delete {
                object: object.clone()
            }
        );
        assert!(!GroupAction::Delete.is_write() && !action.is_write());
        let scale = GroupAction::Scale { replicas: 3 };
        assert_eq!(
            scale.on(object.clone()),
            ProtectedAction::Scale {
                object,
                replicas: 3
            }
        );
        assert!(scale.is_write());
    }
}
