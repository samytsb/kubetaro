//! The page "What changed": what moved in the cluster, in order of time (J1 to J7 of
//! `docs/behaviour.md`).
//!
//! # What the UI sends and receives
//!
//! - [`crate::Command::SubscribeChanges`] starts the subscription with a [`ChangeQuery`]
//!   (or changes the query of the one that runs). The host answers at its next tick with
//!   [`crate::Event::ChangesUpdated`] (a [`ChangeList`]), then sends it again when it
//!   changed, at most every [`CHANGES_INTERVAL_MS`].
//! - [`crate::Command::UnsubscribeChanges`] stops the events (never stale). The host goes
//!   on recording: the page only reads.
//!
//! # What a line is
//!
//! One [`Change`] is one thing that happened, already grouped by the host: the failures of
//! the Pods of one workload, a rollout, the deletions of one kind at one moment. A
//! [`ChangeGap`] is a time nobody watched. The last line comes first.
//!
//! Names, Kubernetes kinds, reason codes, revisions and image names only: never a message
//! of the cluster and never a value.

use serde::{Deserialize, Serialize};

use crate::key::{Kind, ObjectKey};
use crate::time::{DurationMillis, UnixMillis};

/// Shortest time between two [`crate::Event::ChangesUpdated`] of one query.
pub const CHANGES_INTERVAL_MS: DurationMillis = 5_000;

/// Most changes in one [`ChangeList`]: the last ones.
pub const CHANGES_MAX: usize = 1_000;

/// Most names in [`ChangeWhat::Deleted`].
pub const CHANGES_MAX_NAMES: usize = 20;

/// How far before a failure its [`ChangeFocus`] looks: 1 hour.
pub const FOCUS_BEFORE_MS: DurationMillis = 60 * 60_000;

/// How far after a failure its [`ChangeFocus`] looks: 5 minutes.
pub const FOCUS_AFTER_MS: DurationMillis = 5 * 60_000;

/// The period of the page.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum ChangeRange {
    /// The last hour.
    Hour,
    /// The last 24 hours.
    #[default]
    Day,
    /// The last 7 days: all that is kept.
    Week,
}

impl ChangeRange {
    /// Every period, the shortest first.
    pub const ALL: [ChangeRange; 3] = [ChangeRange::Hour, ChangeRange::Day, ChangeRange::Week];

    /// Its length.
    pub fn span(self) -> DurationMillis {
        const HOUR: DurationMillis = 60 * 60_000;
        match self {
            ChangeRange::Hour => HOUR,
            ChangeRange::Day => 24 * HOUR,
            ChangeRange::Week => 7 * 24 * HOUR,
        }
    }

    /// The next one, back to the first after the last.
    pub fn next(self) -> ChangeRange {
        match self {
            ChangeRange::Hour => ChangeRange::Day,
            ChangeRange::Day => ChangeRange::Week,
            ChangeRange::Week => ChangeRange::Hour,
        }
    }
}

/// The failure the page is opened around ("Ce qui a changé juste avant").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeFocus {
    /// The object that fails.
    pub object: ObjectKey,
    /// When it started to fail.
    pub at: UnixMillis,
}

/// What the page shows.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ChangeQuery {
    /// The period, not read when there is a `focus`.
    pub range: ChangeRange,
    /// The namespaces picked for every list (empty: all of them), not read when there is a
    /// `focus`. What has no namespace is in all of them.
    pub namespaces: Vec<String>,
    /// The failure to look around.
    pub focus: Option<ChangeFocus>,
}

/// The tabs of the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeGroup {
    /// The versions of the workloads, and the workloads deleted.
    Versions,
    /// The Argo CD Applications.
    ArgoCd,
    /// The Pods that fail and recover.
    Pods,
    /// ExternalSecrets, their stores, Secrets, ConfigMaps.
    Configuration,
}

/// The identity of a line, stable from one list to the next: the record of the host, and
/// whether the line is its end (a recovery).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ChangeId {
    /// The number of the record.
    pub record: u64,
    /// The line is the end of what the record tells.
    pub end: bool,
}

/// What happened to the object of a [`Change`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "what", rename_all = "snake_case")]
pub enum ChangeWhat {
    /// A new Pod template of a Deployment, a StatefulSet or a DaemonSet.
    Version {
        /// The revision of the Deployment, once its reading gave it.
        number: Option<u32>,
        /// The image that changed; `None` when the images are the same ones.
        image: Option<String>,
        /// The image it replaces; `None` when the container is new.
        before: Option<String>,
    },
    /// A sync of an Argo CD Application.
    Synced {
        /// The revision synced.
        revision: Option<String>,
        /// Whether Argo CD started it by itself; `None` when it does not say.
        automated: Option<bool>,
    },
    /// The last operation of an Argo CD Application failed.
    SyncFailed {
        /// The revision it tried.
        revision: Option<String>,
        /// Whether Argo CD started it by itself; `None` when it does not say.
        automated: Option<bool>,
    },
    /// Pods of the object fail.
    Failing {
        /// How many at the same time, at most.
        pods: u32,
        /// Why, as the cluster spells it (`CrashLoopBackOff`).
        reasons: Vec<String>,
        /// How long it lasted, for a short failure that has no line for its end.
        lasted: Option<DurationMillis>,
    },
    /// None of its Pods fails any more.
    Recovered {
        /// How long they failed.
        after: DurationMillis,
    },
    /// An ExternalSecret or a store is not ready any more.
    NotReady {
        /// The reason of its condition.
        reason: Option<String>,
        /// How long it lasted, for a short failure that has no line for its end.
        lasted: Option<DurationMillis>,
    },
    /// An ExternalSecret or a store is ready again.
    Ready {
        /// How long it was not.
        after: DurationMillis,
    },
    /// A Secret was written.
    Written {
        /// How many times, in the 10 minutes of the line.
        times: u32,
    },
    /// The object was deleted, alone or with others of its kind and namespace.
    Deleted {
        /// How many objects.
        count: u32,
        /// Their names, at most [`CHANGES_MAX_NAMES`].
        names: Vec<String>,
    },
}

/// One thing that happened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    /// Its identity.
    pub id: ChangeId,
    /// When.
    pub at: UnixMillis,
    /// `at` is the time it happened. When it is not, it is the time it was found: it
    /// happened before.
    pub exact: bool,
    /// It happened while nobody watched, or was found after such a time.
    pub unseen: bool,
    /// The object.
    pub object: ObjectKey,
    /// Its Kubernetes kind, never translated (`Deployment`).
    pub kind: String,
    /// The namespace an Argo CD Application deploys to, when it is not its own.
    pub deploys_to: Option<String>,
    /// What happened to it.
    pub what: ChangeWhat,
}

impl Change {
    /// The tab the change is in.
    pub fn group(&self) -> ChangeGroup {
        match &self.what {
            ChangeWhat::Version { .. } => ChangeGroup::Versions,
            ChangeWhat::Synced { .. } | ChangeWhat::SyncFailed { .. } => ChangeGroup::ArgoCd,
            ChangeWhat::Failing { .. } | ChangeWhat::Recovered { .. } => ChangeGroup::Pods,
            ChangeWhat::Deleted { .. } => match self.kind.as_str() {
                "Application" => ChangeGroup::ArgoCd,
                "Deployment" => ChangeGroup::Versions,
                _ => ChangeGroup::Configuration,
            },
            ChangeWhat::NotReady { .. } | ChangeWhat::Ready { .. } | ChangeWhat::Written { .. } => {
                ChangeGroup::Configuration
            }
        }
    }

    /// Whether something broke (the dot of the line, its words in the failure colour).
    pub fn is_failure(&self) -> bool {
        matches!(
            self.what,
            ChangeWhat::Failing { .. }
                | ChangeWhat::NotReady { .. }
                | ChangeWhat::SyncFailed { .. }
        )
    }

    /// Whether the app can open the object: it is not gone, and it is of a kind it knows.
    pub fn opens(&self) -> bool {
        !matches!(self.what, ChangeWhat::Deleted { .. }) && self.object.kind != Kind::Owner
    }
}

/// Why nobody watched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GapReason {
    /// The app was closed, or on another cluster.
    Closed,
    /// The app was open on this cluster, without a connection.
    Offline,
}

/// A time nobody watched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeGap {
    /// Its start.
    pub from: UnixMillis,
    /// Its end; `None` while it lasts.
    pub to: Option<UnixMillis>,
    /// Why.
    pub reason: GapReason,
}

/// One line of the page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "line", rename_all = "snake_case")]
pub enum ChangeLine {
    /// Something happened.
    Change(Box<Change>),
    /// Nobody watched.
    Gap(ChangeGap),
}

/// The content of the page, the last line first.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ChangeList {
    /// When the host built it.
    pub at: UnixMillis,
    /// What was asked. The time of its focus is the one of the failure recorded, when there
    /// is one: an issue may only know since when its Pods are not ready.
    pub query: ChangeQuery,
    /// The start of what it covers.
    pub from: UnixMillis,
    /// The end of what it covers.
    pub to: UnixMillis,
    /// The lines.
    pub lines: Vec<ChangeLine>,
    /// Older changes of the period were left out ([`CHANGES_MAX`]).
    pub cut: bool,
    /// Since when this cluster is followed, when that is inside the period: nothing was
    /// recorded before.
    pub followed_since: Option<UnixMillis>,
    /// Before this time, inside the period, an older app recorded the ExternalSecrets only.
    pub external_secrets_only_before: Option<UnixMillis>,
    /// The line of the failure of the focus.
    pub current: Option<ChangeId>,
}

impl ChangeList {
    /// The changes, without the gaps.
    pub fn changes(&self) -> impl Iterator<Item = &Change> {
        self.lines.iter().filter_map(|line| match line {
            ChangeLine::Change(change) => Some(&**change),
            ChangeLine::Gap(_) => None,
        })
    }

    /// The gaps.
    pub fn gaps(&self) -> impl Iterator<Item = &ChangeGap> {
        self.lines.iter().filter_map(|line| match line {
            ChangeLine::Gap(gap) => Some(gap),
            ChangeLine::Change(_) => None,
        })
    }

    /// Whether the whole period was watched, by an app that records everything: only then
    /// may a list without a change say that nothing changed.
    pub fn is_fully_watched(&self) -> bool {
        self.gaps().next().is_none()
            && self.followed_since.is_none()
            && self.external_secrets_only_before.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resources::ResourceId;

    fn change(kind: &str, what: ChangeWhat) -> Change {
        Change {
            id: ChangeId {
                record: 1,
                end: false,
            },
            at: 10,
            exact: true,
            unseen: false,
            object: ObjectKey::namespaced(
                Kind::Resource(ResourceId::of("apps", "deployments")),
                "checkout",
                "api",
            ),
            kind: kind.to_string(),
            deploys_to: None,
            what,
        }
    }

    fn deleted() -> ChangeWhat {
        ChangeWhat::Deleted {
            count: 1,
            names: vec!["api".to_string()],
        }
    }

    #[test]
    fn a_deletion_is_in_the_tab_of_its_kind_and_does_not_open() {
        assert_eq!(
            change("Deployment", deleted()).group(),
            ChangeGroup::Versions
        );
        assert_eq!(
            change("Application", deleted()).group(),
            ChangeGroup::ArgoCd
        );
        assert_eq!(
            change("ConfigMap", deleted()).group(),
            ChangeGroup::Configuration
        );
        assert!(!change("Deployment", deleted()).opens());
        assert!(change("Secret", ChangeWhat::Written { times: 1 }).opens());
    }

    #[test]
    fn the_period_goes_round() {
        let mut range = ChangeRange::default();
        assert_eq!(range, ChangeRange::Day);
        for _ in ChangeRange::ALL {
            range = range.next();
        }
        assert_eq!(range, ChangeRange::Day);
    }

    #[test]
    fn nothing_changed_needs_a_period_watched_to_its_end() {
        let mut list = ChangeList::default();
        assert!(list.is_fully_watched());
        list.lines.push(ChangeLine::Gap(ChangeGap {
            from: 1,
            to: None,
            reason: GapReason::Offline,
        }));
        assert!(!list.is_fully_watched());
        let list = ChangeList {
            followed_since: Some(5),
            ..ChangeList::default()
        };
        assert!(!list.is_fully_watched());
    }
}
