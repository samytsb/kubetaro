//! What moved in the cluster, for the page "What changed" ([`kd_api::changes`], J1 to J7
//! of `docs/behaviour.md`).
//!
//! - [`ChangeRecorder`] (owned by the engine) is always on. It is told each object the
//!   watches bring and what the periodic readings say, and keeps one [`ChangeRecord`] per
//!   thing that happened: the grouping is done once, here, never when the page is drawn.
//!   A record whose failure lasts is updated in place.
//! - [`versions`]: a new Pod template of a workload, from the label of its Pods; no
//!   ReplicaSet is ever read.
//! - [`failures`]: the Pods of one workload that fail, from the first one to the last.
//! - [`applications`]: the history of an Argo CD Application (one `GET`, and what is kept
//!   of it).
//! - [`watched`]: when the cluster was watched, so that the other times are said.
//! - [`page`]: the lines of a [`kd_api::ChangeQuery`].
//!
//! The records are kept for 7 days in the store of the partition, next to the journal
//! ([`crate::store::changes`]): names, kinds, reason codes, numbers, times and image names.
//! [`safe_code`] and [`safe_image`] refuse anything that does not look like one: a message
//! of the cluster never gets in.

pub mod applications;
pub mod failures;
pub mod page;
mod recorder;
pub mod versions;
pub mod watched;

#[cfg(test)]
mod tests;

use kd_api::time::DurationMillis;
use kd_api::{ObjectKey, UnixMillis};
use serde::{Deserialize, Serialize};

pub use self::applications::{ApplicationHistory, ApplicationReading, read_application};
pub use self::page::build;
pub use self::recorder::{
    ChangeRecorder, ChangeWrites, DeploymentReading, LoadedChanges, Readiness, Seen,
};
pub use self::watched::WatchedSpan;

/// How long a record is kept: 7 days, like the journal.
pub const CHANGES_RETENTION_MS: DurationMillis = 7 * 24 * 60 * 60_000;

/// Most records kept (about 5 MB); beyond, the oldest go.
pub const MAX_RECORDS: usize = 20_000;

/// A failure is over when nothing failed for this long.
pub const QUIET_MS: DurationMillis = 2 * 60_000;

/// A failure shorter than this is one line that says how long, and Pods without a Node for
/// less are not a line.
pub const SHORT_MS: DurationMillis = 5 * 60_000;

/// Two deletions of one kind in one namespace closer than this are one line.
pub const DELETIONS_TOGETHER_MS: DurationMillis = 60_000;

/// The writes of one Secret within this time are one line.
pub const WRITES_TOGETHER_MS: DurationMillis = 10 * 60_000;

/// The end of a failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordEnd {
    /// When.
    pub at: UnixMillis,
    /// `at` is when it ended; otherwise when the app found that it had.
    pub exact: bool,
    /// It works again; `false` when what failed is only gone.
    pub recovered: bool,
}

/// What a record tells.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "what", rename_all = "snake_case")]
pub enum Recorded {
    /// A new Pod template.
    Version {
        /// The revision of the Deployment.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        number: Option<u32>,
        /// The image that changed.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        image: Option<String>,
        /// The image it replaces.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<String>,
    },
    /// A sync of an Application.
    Synced {
        /// The revision.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        revision: Option<String>,
        /// Started by Argo CD itself.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        automated: Option<bool>,
    },
    /// An operation of an Application failed.
    SyncFailed {
        /// The revision.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        revision: Option<String>,
        /// Started by Argo CD itself.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        automated: Option<bool>,
    },
    /// Pods of a workload fail.
    Failing {
        /// How many at the same time, at most.
        pods: u32,
        /// Why.
        reasons: Vec<String>,
        /// The end; `None` while it lasts.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        end: Option<RecordEnd>,
    },
    /// An ExternalSecret or a store is not ready.
    NotReady {
        /// The reason of its condition.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
        /// The end; `None` while it lasts.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        end: Option<RecordEnd>,
    },
    /// A Secret was written.
    Written {
        /// How many times.
        times: u32,
    },
    /// Objects of one kind and namespace were deleted.
    Deleted {
        /// How many.
        count: u32,
        /// Their names, the first ones.
        names: Vec<String>,
        /// When the last one was.
        last: UnixMillis,
    },
}

impl Recorded {
    /// The end of a failure that is over.
    pub fn end(&self) -> Option<RecordEnd> {
        match self {
            Recorded::Failing { end, .. } | Recorded::NotReady { end, .. } => *end,
            _ => None,
        }
    }

    /// Whether this is a failure that lasts.
    pub fn is_open(&self) -> bool {
        matches!(
            self,
            Recorded::Failing { end: None, .. } | Recorded::NotReady { end: None, .. }
        )
    }
}

/// One thing that happened, as the store keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeRecord {
    /// Its number in this partition.
    pub id: u64,
    /// When it happened, or started.
    pub at: UnixMillis,
    /// `at` is that time; otherwise the time it was found, after a time nobody watched.
    pub exact: bool,
    /// The object.
    pub object: ObjectKey,
    /// Its Kubernetes kind.
    pub kind: String,
    /// The namespace an Application deploys to, when it is not its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deploys_to: Option<String>,
    /// What happened.
    pub change: Recorded,
}

impl ChangeRecord {
    /// The last time the record tells of: a failure that lasts is of now.
    pub fn last_at(&self, now: UnixMillis) -> UnixMillis {
        match &self.change {
            change if change.is_open() => now.max(self.at),
            Recorded::Deleted { last, .. } => (*last).max(self.at),
            change => change.end().map_or(self.at, |end| end.at.max(self.at)),
        }
    }
}

/// `text` when it is a code as Kubernetes writes them (`CrashLoopBackOff`,
/// `SecretSyncedError`), a revision or a version: letters, digits and `. _ - / + :`, at
/// most 128 of them. A sentence is not one.
pub fn safe_code(text: &str) -> Option<String> {
    let code = !text.is_empty()
        && text.len() <= 128
        && text.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b'/' | b'+' | b':')
        });
    code.then(|| text.to_string())
}

/// `text` when it is the name of an image (`registry/team/api:2.4.0@sha256:…`), at most
/// 300 characters. An address with a user in it is not one.
pub fn safe_image(text: &str) -> Option<String> {
    let name = !text.is_empty()
        && text.len() <= 300
        && text.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b'/' | b':' | b'@')
        });
    // In an image, what follows `@` is a digest.
    let digest = text
        .split_once('@')
        .is_none_or(|(_, digest)| digest.starts_with("sha256:") || digest.starts_with("sha512:"));
    (name && digest).then(|| text.to_string())
}
