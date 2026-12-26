//! The reads of the page of the rules on the `kd-io` thread ([`ComplianceTasks`]).
//!
//! - They run as tokio tasks over the session transport: the rules (`kd_core::compliance`),
//!   the lists of the reports and the whole reports (`kd_core::scans`). What each read goes to
//!   the engine thread as [`EngineInput::Compliance`]. A newer list, `Cancel` or the end of the
//!   session aborts those before. Outside a session nothing is read and nothing is answered:
//!   the engine thread asks again once connected.
//! - A 403 gets the `kubectl auth can-i` command of what was refused, and the user.
//! - The log has numbers only: never a name, never a word of a rule or of a report.

use crossbeam_channel::Sender;
use futures_util::{StreamExt, stream};
use kd_api::compliance::{ComplianceGap, ComplianceRead};
use kd_api::scans::ScanRead;
use kd_core::compliance::{gap, read_definitions};
use kd_core::scans::{Missing, gap as report_gap, read_lists, read_rules};
use tokio::task::AbortHandle;

use super::{ClusterSession, EngineInput};
use crate::compliance::{ComplianceInput, ComplianceTask};

/// The whole reports read at the same time.
const REPORTS_AT_ONCE: usize = 4;

/// The reads in flight.
pub(super) struct ComplianceTasks {
    inputs: Sender<EngineInput>,
    rules: Option<AbortHandle>,
    reports: Vec<AbortHandle>,
}

/// What of the reports is missing, as the page says it.
fn missing_reports(missing: &Missing, session: &ClusterSession) -> ComplianceGap {
    let own = report_gap(missing, &session.context, session.user.as_deref());
    ComplianceGap {
        read: match own.read {
            ScanRead::Checks => ComplianceRead::Checks,
            ScanRead::Images | ScanRead::Policies => ComplianceRead::Reports,
        },
        resource: format!("{}.{}", missing.kind.plural, missing.kind.group),
        why: own.why,
        namespace: own.namespace,
        command: own.command,
        user: own.user,
    }
}

impl ComplianceTasks {
    /// Nothing in flight.
    pub(super) fn new(inputs: Sender<EngineInput>) -> Self {
        ComplianceTasks {
            inputs,
            rules: None,
            reports: Vec::new(),
        }
    }

    /// Runs one task. `session` is the connected session, if any.
    pub(super) fn execute(&mut self, task: ComplianceTask, session: Option<&ClusterSession>) {
        match &task {
            ComplianceTask::Wholes { .. } => {}
            ComplianceTask::Rules { .. } => self.cancel_rules(),
            ComplianceTask::Reports { .. } => self.cancel_reports(),
            ComplianceTask::Cancel => self.cancel(),
        }
        let Some(session) = session.cloned() else {
            return;
        };
        match task {
            ComplianceTask::Cancel => {}
            ComplianceTask::Rules {
                id,
                kinds,
                namespaces,
            } => {
                self.rules = Some(self.spawn(async move {
                    let found = read_definitions(&*session.transport, &kinds, &namespaces).await;
                    tracing::debug!(
                        rules = found.len(),
                        missing = found.missing.len(),
                        "rules read"
                    );
                    let gaps = found
                        .missing
                        .iter()
                        .map(|missing| gap(missing, &session.context, session.user.as_deref()))
                        .collect();
                    ComplianceInput::Rules {
                        id,
                        found: Box::new(found),
                        gaps,
                    }
                }));
            }
            ComplianceTask::Reports {
                id,
                kinds,
                namespaces,
            } => {
                let task = self.spawn(async move {
                    let lists = read_lists(&*session.transport, &kinds, &namespaces).await;
                    tracing::debug!(
                        reports = lists.rules.len(),
                        missing = lists.missing.len(),
                        "reports about rules listed"
                    );
                    let gaps = lists
                        .missing
                        .iter()
                        .map(|missing| missing_reports(missing, &session))
                        .collect();
                    ComplianceInput::Reports {
                        id,
                        lists: Box::new(lists),
                        gaps,
                    }
                });
                self.reports.push(task);
            }
            ComplianceTask::Wholes { id, reports } => {
                let task = self.spawn(async move {
                    let session = &session;
                    let reports: Vec<_> = stream::iter(reports)
                        .map(|at| async move {
                            let read = read_rules(&*session.transport, &at).await;
                            (at, read)
                        })
                        .buffer_unordered(REPORTS_AT_ONCE)
                        .collect()
                        .await;
                    tracing::debug!(count = reports.len(), "whole reports about rules read");
                    ComplianceInput::Wholes { id, reports }
                });
                self.reports.retain(|own| !own.is_finished());
                self.reports.push(task);
            }
        }
    }

    /// Reads one part and sends it.
    fn spawn(&self, read: impl Future<Output = ComplianceInput> + Send + 'static) -> AbortHandle {
        let inputs = self.inputs.clone();
        tokio::spawn(async move {
            let _ = inputs.send(EngineInput::Compliance(read.await));
        })
        .abort_handle()
    }

    fn cancel_rules(&mut self) {
        if let Some(running) = self.rules.take() {
            running.abort();
        }
    }

    fn cancel_reports(&mut self) {
        for running in self.reports.drain(..) {
            running.abort();
        }
    }

    /// Aborts what is in flight (its connections close; its answers never come).
    pub(super) fn cancel(&mut self) {
        self.cancel_rules();
        self.cancel_reports();
    }
}

impl Drop for ComplianceTasks {
    fn drop(&mut self) {
        self.cancel();
    }
}
