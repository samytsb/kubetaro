//! The syncs of the Argo CD Applications.
//!
//! The reading of the Applications ([`crate::overview::probe`]) gives the sync status and
//! the revision of each. When one of the two moved, the Application is read once (a plain
//! `GET`, [`read_application`]): its `status.history` has the syncs, with the time Argo CD
//! wrote, and its `status.operationState` the last operation, which may have failed.
//!
//! Of the object only [`ApplicationHistory`] is kept: revisions, times, whether Argo CD
//! started the sync by itself, and the namespace it deploys to. Never the name of who
//! started it, and never a message.

use http::header;
use kd_api::resources::argo;
use kd_api::{Code, ObjectKey, UnixMillis};
use serde::Deserialize;

use super::safe_code;
use crate::delete::path_part;
use crate::live::ApiTransport;
use crate::model::time::parse_rfc3339_millis;
use crate::overview::Probe;
use crate::overview::probe::{Failure, exchange};
use crate::watch::ListScheduler;

/// One Application of a reading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplicationReading {
    /// Its key.
    pub key: ObjectKey,
    /// `Synced`, `OutOfSync`.
    pub sync: Option<String>,
    /// The revision, for an Application with one source.
    pub revision: Option<String>,
}

/// One sync of the history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplicationSync {
    /// `deployedAt`.
    pub at: UnixMillis,
    /// The revision; `None` with several sources.
    pub revision: Option<String>,
    /// Argo CD started it by itself.
    pub automated: Option<bool>,
}

/// What the last operation is doing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApplicationOperation {
    /// It runs: its end is not known yet.
    Running,
    /// It failed.
    Failed(ApplicationSync),
    /// Another end, or no operation.
    Done,
}

/// What is kept of an Application that was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplicationHistory {
    /// The namespace it deploys to.
    pub destination: Option<String>,
    /// Its syncs, the oldest first.
    pub syncs: Vec<ApplicationSync>,
    /// Its last operation.
    pub operation: ApplicationOperation,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Wire {
    spec: WireSpec,
    status: WireStatus,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct WireSpec {
    destination: WireDestination,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct WireDestination {
    namespace: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct WireStatus {
    history: Option<Vec<WireSync>>,
    operation_state: Option<WireOperation>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct WireSync {
    deployed_at: Option<String>,
    revision: Option<String>,
    initiated_by: Option<WireStarter>,
}

/// Who started an operation: the name is not read.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct WireStarter {
    automated: bool,
    username: Option<serde::de::IgnoredAny>,
}

impl WireStarter {
    /// `None` when Argo CD does not say.
    fn automated(&self) -> Option<bool> {
        (self.automated || self.username.is_some()).then_some(self.automated)
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct WireOperation {
    phase: Option<String>,
    finished_at: Option<String>,
    operation: WireOperationSpec,
    sync_result: Option<WireSyncResult>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct WireOperationSpec {
    initiated_by: Option<WireStarter>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct WireSyncResult {
    revision: Option<String>,
}

fn time(text: Option<&str>) -> Option<UnixMillis> {
    text.and_then(|text| parse_rfc3339_millis(text).ok())
}

fn code(text: Option<&str>) -> Option<String> {
    text.and_then(safe_code)
}

impl ApplicationHistory {
    /// Reads what is kept of the JSON of an Application.
    pub fn parse(body: &[u8]) -> Option<ApplicationHistory> {
        let wire: Wire = serde_json::from_slice(body).ok()?;
        let mut syncs: Vec<ApplicationSync> = wire
            .status
            .history
            .unwrap_or_default()
            .iter()
            .filter_map(|sync| {
                Some(ApplicationSync {
                    at: time(sync.deployed_at.as_deref())?,
                    revision: code(sync.revision.as_deref()),
                    automated: sync.initiated_by.as_ref().and_then(WireStarter::automated),
                })
            })
            .collect();
        syncs.sort_by_key(|sync| sync.at);
        let operation = match wire.status.operation_state {
            Some(state) => match (state.phase.as_deref(), time(state.finished_at.as_deref())) {
                (Some("Running" | "Terminating"), _) => ApplicationOperation::Running,
                (Some("Failed" | "Error"), Some(at)) => {
                    ApplicationOperation::Failed(ApplicationSync {
                        at,
                        revision: code(
                            state
                                .sync_result
                                .as_ref()
                                .and_then(|result| result.revision.as_deref()),
                        ),
                        automated: state
                            .operation
                            .initiated_by
                            .as_ref()
                            .and_then(WireStarter::automated),
                    })
                }
                _ => ApplicationOperation::Done,
            },
            None => ApplicationOperation::Done,
        };
        Some(ApplicationHistory {
            destination: code(wire.spec.destination.namespace.as_deref()),
            syncs,
            operation,
        })
    }
}

/// Reads one Application, with the pace of the periodic readings: one permit of the LIST
/// scheduler, no retry.
pub async fn read_application(
    transport: &dyn ApiTransport,
    scheduler: &ListScheduler,
    key: &ObjectKey,
) -> Result<ApplicationHistory, Code> {
    let name = &key.name;
    let Some(namespace) = key
        .namespace
        .as_deref()
        .filter(|namespace| path_part(namespace, false) && path_part(name, false))
    else {
        return Err(Code::DetailNotFound);
    };
    let base = Probe::Applications
        .collection()
        .trim_end_matches(argo::APPLICATIONS);
    let request = http::Request::get(format!(
        "{base}namespaces/{namespace}/{}/{name}",
        argo::APPLICATIONS
    ))
    .header(header::ACCEPT, "application/json")
    .body(Vec::new())
    .map_err(|_| Code::DetailNotFound)?;
    let body = exchange(transport, scheduler, request, false)
        .await
        .map_err(|failure| match failure {
            Failure::Forbidden => Code::RbacForbidden,
            Failure::TooLarge => Code::WatchError,
            Failure::Failed(code, _) => code,
        })?;
    ApplicationHistory::parse(&body).ok_or(Code::WatchError)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_history_keeps_revisions_and_times_and_no_name() {
        let body = br#"{
            "apiVersion": "argoproj.io/v1alpha1", "kind": "Application",
            "metadata": {"name": "checkout", "namespace": "argocd"},
            "spec": {"destination": {"namespace": "checkout", "server": "https://x"},
                "source": {"helm": {"parameters": [{"name": "password", "value": "KDCANARY"}]}}},
            "status": {
                "history": [
                    {"id": 2, "deployedAt": "2025-12-25T13:01:00Z", "revision": "3f2a91c0",
                     "initiatedBy": {"automated": true}},
                    {"id": 1, "deployedAt": "2025-12-24T13:01:00Z", "revision": "b81c0d4",
                     "initiatedBy": {"username": "alice@example.com"}},
                    {"id": 0, "deployedAt": "2025-12-23T13:01:00Z", "revisions": ["a", "b"]}
                ],
                "operationState": {"phase": "Failed", "message": "one or more objects failed",
                    "finishedAt": "2025-12-25T14:00:00Z",
                    "operation": {"initiatedBy": {"username": "alice@example.com"}},
                    "syncResult": {"revision": "77aa"}}
            }}"#;
        let history = ApplicationHistory::parse(body).expect("an Application");
        assert_eq!(history.destination.as_deref(), Some("checkout"));
        let told: Vec<_> = history
            .syncs
            .iter()
            .map(|sync| (sync.revision.as_deref(), sync.automated))
            .collect();
        assert_eq!(
            told,
            [
                (None, None),
                (Some("b81c0d4"), Some(false)),
                (Some("3f2a91c0"), Some(true)),
            ]
        );
        let ApplicationOperation::Failed(failed) = &history.operation else {
            panic!("{:?}", history.operation);
        };
        assert_eq!(failed.revision.as_deref(), Some("77aa"));
        let text = format!("{history:?}");
        for secret in ["alice", "KDCANARY", "objects failed"] {
            assert!(!text.contains(secret), "{secret} was kept");
        }
    }

    #[test]
    fn an_operation_that_runs_has_no_end_yet() {
        let body = br#"{"status": {"operationState": {"phase": "Running"}}}"#;
        let history = ApplicationHistory::parse(body).expect("an Application");
        assert_eq!(history.operation, ApplicationOperation::Running);
        assert!(history.syncs.is_empty());
        assert_eq!(ApplicationHistory::parse(b"<html>"), None);
    }
}
