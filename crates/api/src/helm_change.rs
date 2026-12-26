//! Changing a Helm release: its upgrade (its values, its chart, or both) and its roll back
//! to an older revision, prepared on the page of the release, then run by the `helm` of the
//! user.
//!
//! # Two steps
//!
//! 1. A change is **prepared**: what it does is read or simulated, and nothing in the
//!    cluster moves. A UI follows it in a [`ChangeView`]: an upgrade is edited
//!    ([`UpgradeBase`]), then simulated by `helm`; a roll back is read from two revisions.
//!    Both end with a [`ChangeReview`]: what changes, object by object.
//! 2. The change is **run** once its popup is confirmed ([`crate::protected`]): a UI follows
//!    it in a [`ReleaseOperation`], one at a time for each release.
//!
//! # Values are secret
//!
//! The values of a release often hold passwords, and so can what `helm` says of them. None of
//! these types has a JSON form, and nothing of them is in a command, an event, a log, the
//! store, the diagnostic report or what the assistant reads: they go from the host to the UI
//! by a handle of their own, as the files of a container do. A protected action carries the
//! number of the change ([`ChangeId`]) and nothing else. The free texts are
//! [`RevealedValue`]s, and `Debug` prints counts only where a value could be.

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use crate::codes::{Code, Params};
use crate::edit::{EditChange, EditChangeKind};
use crate::helm::{ReleaseChart, ReleaseObject};
use crate::key::ObjectKey;
use crate::secret_values::RevealedValue;
use crate::time::UnixMillis;

/// Number of a change, never given twice.
pub type ChangeId = u64;

/// Most objects of a review listed ([`ChangeReview::more_objects`] counts the others).
pub const MAX_CHANGED_OBJECTS: usize = 500;

/// Most versions of a chart listed.
pub const MAX_CHART_VERSIONS: usize = 200;

/// Largest text of the values, in bytes: a release is one Secret, of 1 MiB at most.
pub const MAX_VALUES_BYTES: usize = 1024 * 1024;

/// The first minor version of Helm 3 that simulates an upgrade against the cluster
/// (`--dry-run=server`).
pub const HELM_3_MINOR: u32 = 13;

/// The `helm` of this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HelmProgram {
    /// Not looked for yet: the environment is still read.
    #[default]
    Unknown,
    /// There is none on the `PATH`.
    Missing,
    /// There is one.
    Found,
}

/// What a change does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeGoal {
    /// New values, another chart, or both.
    Upgrade,
    /// An older revision comes back.
    Rollback {
        /// That revision.
        to: u32,
    },
}

/// Where the chart of an upgrade comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChartSource {
    /// The one of the release, as its revision keeps it.
    Kept,
    /// A chart of a repository `helm` knows.
    Repository {
        /// Its name with its repository (`bitnami/redis`).
        chart: String,
        /// Its version.
        version: String,
    },
    /// An address typed by the user.
    Address {
        /// An `oci://` reference, the URL of a repository, or the one of a `.tgz`.
        reference: String,
        /// The version; empty: the latest one.
        version: String,
    },
    /// A folder or a `.tgz` of this computer.
    Local(PathBuf),
}

/// Whether the chart a revision keeps can be used again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeptChart {
    /// It is whole.
    Whole,
    /// It depends on other charts, which Helm does not keep in a release.
    Depends(Vec<String>),
    /// It cannot be read.
    Unreadable,
}

/// What an upgrade starts from: the latest revision of the release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpgradeBase {
    /// Its chart.
    pub chart: ReleaseChart,
    /// Whether that chart can be used again.
    pub kept: KeptChart,
    /// The values the user set, in YAML: empty when there is none.
    pub values: RevealedValue,
}

/// One object a change touches.
#[derive(Clone, PartialEq, Eq)]
pub struct ObjectChange {
    /// The object.
    pub object: ReleaseObject,
    /// Added, removed or changed.
    pub kind: EditChangeKind,
    /// The fields that change, for a changed object, at most
    /// [`crate::edit::MAX_EDIT_CHANGES`]. A value of a Secret is masked.
    pub fields: Vec<EditChange>,
    /// How many more fields change.
    pub more_fields: u32,
}

impl ObjectChange {
    /// How many fields change. 0 for a changed object: its text differs in a way that was
    /// not read.
    pub fn field_count(&self) -> usize {
        self.fields.len() + self.more_fields as usize
    }
}

impl fmt::Debug for ObjectChange {
    /// No value: only which object, and how many fields.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ObjectChange")
            .field("object", &self.object)
            .field("kind", &self.kind)
            .field("fields", &self.field_count())
            .finish()
    }
}

/// Something the chart runs around the change (a hook of Helm).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeHook {
    /// The Kubernetes kind of what runs (`Job`), sanitized.
    pub kind: String,
    /// Its name, sanitized.
    pub name: String,
    /// It runs before the change (after it otherwise).
    pub before: bool,
}

/// What a change does, before it is run.
#[derive(Clone, PartialEq, Eq)]
pub struct ChangeReview {
    /// The chart now.
    pub chart_before: ReleaseChart,
    /// The chart after.
    pub chart_after: ReleaseChart,
    /// The objects added, changed or removed, at most [`MAX_CHANGED_OBJECTS`].
    pub objects: Vec<ObjectChange>,
    /// How many more are.
    pub more_objects: u32,
    /// How many objects stay as they are.
    pub same_objects: u32,
    /// The values of the user that change, at most [`crate::edit::MAX_EDIT_CHANGES`]. One
    /// that is in a Secret of the release is masked.
    pub values: Vec<EditChange>,
    /// How many more values change.
    pub more_values: u32,
    /// What the chart runs before and after.
    pub hooks: Vec<ChangeHook>,
    /// Flux deploys this release: it will put its own version back.
    pub flux: bool,
}

impl ChangeReview {
    /// How many objects are added, changed and removed (those listed).
    pub fn counts(&self) -> ChangeCounts {
        let count = |kind: EditChangeKind| {
            let found = self.objects.iter().filter(|object| object.kind == kind);
            u32::try_from(found.count()).unwrap_or(u32::MAX)
        };
        ChangeCounts {
            added: count(EditChangeKind::Added),
            changed: count(EditChangeKind::Changed),
            removed: count(EditChangeKind::Removed),
            more: self.more_objects,
        }
    }
}

impl fmt::Debug for ChangeReview {
    /// Counts only: the fields hold values.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ChangeReview")
            .field("counts", &self.counts())
            .field("values", &self.values.len())
            .field("hooks", &self.hooks.len())
            .field("flux", &self.flux)
            .finish()
    }
}

/// How many objects a change touches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ChangeCounts {
    /// New ones.
    pub added: u32,
    /// Changed ones.
    pub changed: u32,
    /// Removed ones.
    pub removed: u32,
    /// Others, not told apart.
    pub more: u32,
}

impl ChangeCounts {
    /// Whether no object is touched.
    pub fn is_empty(self) -> bool {
        self == ChangeCounts::default()
    }
}

/// Why a change cannot be prepared, or was not sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangeProblem {
    /// There is no `helm` on this computer.
    NoHelm,
    /// This `helm` is too old: its version.
    OldHelm(String),
    /// `helm` did not start, or did not say its version.
    HelmUnusable,
    /// `helm` did not finish in time.
    TimedOut,
    /// The app is not connected.
    Offline,
    /// The kubeconfig now leads this context to another cluster or user.
    ContextMoved,
    /// A name of the release, of its namespace or of the context cannot go to `helm`: it
    /// could be read as an option.
    BadName,
    /// The release has a newer revision than the one shown.
    Changed,
    /// Another operation runs on the release.
    Pending,
    /// The revision cannot be read, or the kubeconfig files cannot be given to `helm`: the code
    /// and its parameters (never a value).
    Unread {
        /// The code.
        code: Code,
        /// Its parameters.
        params: Params,
    },
    /// The values hold a second YAML document, from this line: Helm would drop it.
    SecondDocument(u32),
    /// The values are larger than [`MAX_VALUES_BYTES`].
    ValuesTooLarge,
    /// The chart depends on charts that the release does not keep.
    Incomplete(Vec<String>),
    /// No chart is chosen, or its address cannot be used.
    BadChart,
    /// The address holds a password: it would be seen in the list of the programs that run.
    PasswordInAddress,
    /// The chart could not be written in the private folder of the app.
    Disk,
    /// `helm` failed: what it said, for the screen only (`None`: nothing).
    Said(Option<RevealedValue>),
    /// `helm` answered something the app does not read.
    BadAnswer,
}

/// Where the change being prepared is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangeStep {
    /// The revisions are read.
    Reading,
    /// The upgrade is edited; `problem`: why its last simulation failed.
    Editing {
        /// What was wrong.
        problem: Option<ChangeProblem>,
    },
    /// `helm` simulates the upgrade.
    Checking,
    /// What it does is known: it can be confirmed.
    Reviewed(Arc<ChangeReview>),
    /// It was confirmed, and is checked once more before `helm` starts.
    Sending,
    /// It cannot be prepared.
    Failed(ChangeProblem),
}

/// The change being prepared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeView {
    /// Its number: another one each time what it does is read again.
    pub id: ChangeId,
    /// The release.
    pub release: ObjectKey,
    /// The revision it starts from, the latest one.
    pub from: u32,
    /// What it does.
    pub goal: ChangeGoal,
    /// What the upgrade starts from, once read.
    pub base: Option<Arc<UpgradeBase>>,
    /// Where it is.
    pub step: ChangeStep,
}

impl ChangeView {
    /// What it does, once it is known.
    pub fn review(&self) -> Option<&ChangeReview> {
        match &self.step {
            ChangeStep::Reviewed(review) => Some(review),
            _ => None,
        }
    }

    /// Whether something is read, simulated or checked.
    pub fn works(&self) -> bool {
        matches!(
            self.step,
            ChangeStep::Reading | ChangeStep::Checking | ChangeStep::Sending
        )
    }
}

/// One version of a chart in a repository `helm` knows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChartVersion {
    /// The chart with its repository (`bitnami/redis`), sanitized.
    pub chart: String,
    /// Its version, sanitized.
    pub version: String,
    /// The version of the application, sanitized.
    pub app_version: Option<String>,
}

/// The versions of the chart in the repositories `helm` knows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ChartVersions {
    /// `helm` reads them, or updates its list first.
    pub reads: bool,
    /// Those found, as `helm` sorts them (the newest first); `None` before the first answer.
    pub found: Option<Arc<[ChartVersion]>>,
    /// Why they could not be read.
    pub problem: Option<ChangeProblem>,
}

/// What the popup of a change says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeFacts {
    /// What it does.
    pub goal: ChangeGoal,
    /// The latest revision.
    pub from: u32,
    /// The number of the revision it makes.
    pub to: u32,
    /// The chart now.
    pub chart_before: ReleaseChart,
    /// The chart after.
    pub chart_after: ReleaseChart,
    /// The objects it touches.
    pub counts: ChangeCounts,
    /// What the chart runs.
    pub hooks: Vec<ChangeHook>,
    /// Flux deploys this release.
    pub flux: bool,
}

/// How a change that runs is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OperationState {
    /// `helm` runs.
    Running,
    /// `helm` was asked to stop, and has not ended yet.
    Stopping,
    /// It is done.
    Done,
    /// It was stopped: Helm marks its revision as failed.
    Stopped,
    /// It failed.
    Failed {
        /// Why.
        problem: ChangeProblem,
        /// Helm put the revision before it back by itself.
        reverted: bool,
    },
}

/// A change `helm` carries out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseOperation {
    /// The number of the change.
    pub id: ChangeId,
    /// The release.
    pub release: ObjectKey,
    /// What it does.
    pub goal: ChangeGoal,
    /// The latest revision before it.
    pub from: u32,
    /// The number of the revision it makes.
    pub to: u32,
    /// When it started.
    pub started_at: UnixMillis,
    /// How it is.
    pub state: OperationState,
}

impl ReleaseOperation {
    /// Whether `helm` still runs.
    pub fn runs(&self) -> bool {
        matches!(
            self.state,
            OperationState::Running | OperationState::Stopping
        )
    }

    /// Whether it can be stopped: Helm handles the signal during an upgrade only. Killed in
    /// the middle of a roll back, it would leave the release locked. Windows has no such
    /// signal.
    pub fn can_stop(&self) -> bool {
        cfg!(unix) && self.goal == ChangeGoal::Upgrade && self.state == OperationState::Running
    }
}

#[cfg(test)]
mod tests {
    use secrecy::SecretString;

    use super::*;
    use crate::secret_values::RevealedEncoding;

    const WITNESS: &str = "kd-witness-change";

    #[test]
    fn a_change_prints_no_value() {
        let field = EditChange {
            path: "db.password".to_string(),
            kind: EditChangeKind::Changed,
            before: Some(WITNESS.to_string()),
            after: Some(WITNESS.to_string()),
            masked: false,
        };
        let review = ChangeReview {
            chart_before: ReleaseChart::default(),
            chart_after: ReleaseChart::default(),
            objects: vec![ObjectChange {
                object: ReleaseObject {
                    api_version: "v1".to_string(),
                    kind: "ConfigMap".to_string(),
                    namespace: None,
                    name: "web".to_string(),
                },
                kind: EditChangeKind::Changed,
                fields: vec![field.clone()],
                more_fields: 0,
            }],
            more_objects: 0,
            same_objects: 0,
            values: vec![field],
            more_values: 0,
            hooks: Vec::new(),
            flux: false,
        };
        assert_eq!(review.counts().changed, 1);
        let said = RevealedValue::new(RevealedEncoding::Text, SecretString::from(WITNESS));
        let view = ChangeView {
            id: 1,
            release: crate::helm::release_key("shop", "web"),
            from: 3,
            goal: ChangeGoal::Upgrade,
            base: Some(Arc::new(UpgradeBase {
                chart: ReleaseChart::default(),
                kept: KeptChart::Whole,
                values: said.clone(),
            })),
            step: ChangeStep::Reviewed(Arc::new(review.clone())),
        };
        let problem = ChangeProblem::Said(Some(said));
        for text in [
            format!("{view:?}"),
            format!("{:?}", review.objects),
            format!("{problem:?}"),
        ] {
            assert!(!text.contains(WITNESS), "{text}");
        }
    }

    #[test]
    fn only_an_upgrade_that_runs_can_be_stopped() {
        let operation = |goal, state| ReleaseOperation {
            id: 1,
            release: crate::helm::release_key("shop", "web"),
            goal,
            from: 3,
            to: 4,
            started_at: 0,
            state,
        };
        let upgrade = operation(ChangeGoal::Upgrade, OperationState::Running);
        assert_eq!(upgrade.can_stop(), cfg!(unix));
        let stopping = operation(ChangeGoal::Upgrade, OperationState::Stopping);
        assert!(stopping.runs() && !stopping.can_stop());
        let back = operation(ChangeGoal::Rollback { to: 1 }, OperationState::Running);
        assert!(back.runs() && !back.can_stop());
        assert!(!operation(ChangeGoal::Upgrade, OperationState::Done).runs());
    }
}
