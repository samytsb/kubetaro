//! The reads of the reports of the scanners and of the policy engines on the `kd-io` thread
//! ([`ScansTasks`]).
//!
//! - They run as tokio tasks over the session transport (`kd_core::scans`): the lists, the
//!   whole reports, and what is about the workload of the open tab. What each read goes to the
//!   engine thread as [`EngineInput::Scans`]. A newer list, `Cancel` or the end of the session
//!   aborts those of the page; the tab has its own. Outside a session nothing is read and
//!   nothing is answered: the engine thread asks again once connected.
//! - A 403 gets the `kubectl auth can-i` command of what was refused, and the user.
//! - The log has numbers only: never a name, never a word of a report.

use crossbeam_channel::Sender;
use futures_util::{StreamExt, stream};
use kd_api::scans::ScanRead;
use kd_core::scans::{ReportRef, gap, read_image, read_lists, read_rules, read_workload};
use tokio::task::AbortHandle;

use super::{ClusterSession, EngineInput};
use crate::scans::{ScansInput, ScansTask, Whole};

/// The whole reports read at the same time.
const REPORTS_AT_ONCE: usize = 4;

/// The reads in flight.
pub(super) struct ScansTasks {
    inputs: Sender<EngineInput>,
    page: Vec<AbortHandle>,
    tab: Option<AbortHandle>,
}

/// Reads one whole report, and keeps what the page needs of it.
async fn read_whole(session: &ClusterSession, at: ReportRef) -> (ReportRef, Whole) {
    let whole = match at.kind.read {
        ScanRead::Images => {
            let report = read_image(&*session.transport, &at).await;
            Whole::Image(report.map(|report| report.fixes()))
        }
        ScanRead::Checks | ScanRead::Policies => {
            Whole::Rules(read_rules(&*session.transport, &at).await)
        }
    };
    (at, whole)
}

impl ScansTasks {
    /// Nothing in flight.
    pub(super) fn new(inputs: Sender<EngineInput>) -> Self {
        ScansTasks {
            inputs,
            page: Vec::new(),
            tab: None,
        }
    }

    /// Runs one task. `session` is the connected session, if any.
    pub(super) fn execute(&mut self, task: ScansTask, session: Option<&ClusterSession>) {
        match &task {
            // The unfolded image is read beside the others.
            ScansTask::Wholes { .. } => {}
            ScansTask::Lists { .. } | ScansTask::Cancel => self.cancel_page(),
            ScansTask::Workload { .. } | ScansTask::CancelWorkload => self.cancel_tab(),
        }
        let Some(session) = session.cloned() else {
            return;
        };
        match task {
            ScansTask::Cancel | ScansTask::CancelWorkload => {}
            ScansTask::Lists {
                id,
                kinds,
                namespaces,
            } => {
                let task = self.spawn(async move {
                    let lists = read_lists(&*session.transport, &kinds, &namespaces).await;
                    tracing::debug!(
                        images = lists.images.len(),
                        rules = lists.rules.len(),
                        missing = lists.missing.len(),
                        "reports listed"
                    );
                    let gaps = lists
                        .missing
                        .iter()
                        .map(|missing| gap(missing, &session.context, session.user.as_deref()))
                        .collect();
                    ScansInput::Lists {
                        id,
                        lists: Box::new(lists),
                        gaps,
                    }
                });
                self.page.push(task);
            }
            ScansTask::Wholes { id, reports } => {
                let task = self.spawn(async move {
                    let reports: Vec<(ReportRef, Whole)> = stream::iter(reports)
                        .map(|at| read_whole(&session, at))
                        .buffer_unordered(REPORTS_AT_ONCE)
                        .collect()
                        .await;
                    tracing::debug!(count = reports.len(), "whole reports read");
                    ScansInput::Wholes { id, reports }
                });
                self.page.retain(|own| !own.is_finished());
                self.page.push(task);
            }
            ScansTask::Workload { id, kinds, subject } => {
                let task = self.spawn(async move {
                    let now = crate::clock::system_now();
                    let (mut scans, missing) =
                        read_workload(&*session.transport, &kinds, &subject, now).await;
                    scans.gaps = missing
                        .iter()
                        .map(|missing| gap(missing, &session.context, session.user.as_deref()))
                        .collect();
                    ScansInput::Workload {
                        id,
                        scans: Box::new(scans),
                    }
                });
                self.tab = Some(task);
            }
        }
    }

    /// Reads one part and sends it.
    fn spawn(&self, read: impl Future<Output = ScansInput> + Send + 'static) -> AbortHandle {
        let inputs = self.inputs.clone();
        tokio::spawn(async move {
            let _ = inputs.send(EngineInput::Scans(read.await));
        })
        .abort_handle()
    }

    fn cancel_page(&mut self) {
        for running in self.page.drain(..) {
            running.abort();
        }
    }

    fn cancel_tab(&mut self) {
        if let Some(running) = self.tab.take() {
            running.abort();
        }
    }

    /// Aborts what is in flight (its connections close; its answers never come).
    pub(super) fn cancel(&mut self) {
        self.cancel_page();
        self.cancel_tab();
    }
}

impl Drop for ScansTasks {
    fn drop(&mut self) {
        self.cancel();
    }
}
