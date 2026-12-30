//! `helm` on the `kd-io` thread: what a change of a release reads, what `helm` simulates, and
//! the last check of a confirmed one.
//!
//! Everything needs a connected session to start. A change that starts has its own thread:
//! it goes on when the host stops, since the user may open another context meanwhile, and
//! something must read what `helm` says until it ends (it would die at its next word).

use std::path::PathBuf;
use std::sync::{Arc, Once};
use std::time::Duration;

use kd_api::helm::ReleaseSummary;
use kd_api::helm_change::{
    ChangeGoal, ChangeProblem, ChangeReview, ChartSource, ChartVersion, KeptChart, OperationState,
};
use kd_api::{Code, ObjectKey, Params};
use kd_core::helm::{
    Call, Helm, HelmEnd, HelmVersion, Output, Place, PrivateFolder, Remote, Upgradable,
};
use kd_core::resources::ObjectOutcome;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;

use super::ClusterSession;
use super::protected_io::add_can_i;
use super::setup::{self, Target};
use crate::exec_run::{ExecEnvironment, find_helm};
use crate::helm_changes::{Changes, Confirmed, Draft, HelmTask, Upgrade, log_start};
use crate::live::LiveConfig;

/// The longest `helm` may take to say its version, to look in its repositories, to read their
/// list again or to copy a chart, to pack one, and to simulate an upgrade.
const VERSION_DEADLINE: Duration = Duration::from_secs(15);
const SEARCH_DEADLINE: Duration = Duration::from_secs(30);
const DOWNLOAD_DEADLINE: Duration = Duration::from_secs(120);
const PACKAGE_DEADLINE: Duration = Duration::from_secs(60);
const DRY_RUN_DEADLINE: Duration = Duration::from_secs(180);

/// What `helm` ends its error with when it put the revision before back.
const REVERTED: &str = "has been rolled back";

/// What it says when it knows no repository.
const NO_REPOSITORY: &str = "no repositories";

/// What the service needs.
pub(crate) struct HelmService {
    pub(crate) changes: Arc<Changes>,
    pub(crate) tasks: mpsc::UnboundedReceiver<(u64, HelmTask)>,
    /// Where the charts are kept, each in its private folder.
    pub(crate) charts: PathBuf,
}

/// The connected session, and what `helm` starts with.
#[derive(Clone)]
pub(super) struct HelmSession {
    pub(super) cluster: ClusterSession,
    pub(super) environment: ExecEnvironment,
    pub(super) config: LiveConfig,
    pub(super) target: Target,
}

/// Answers the tasks until the host stops. `session`: the connected one, while it runs.
pub(super) async fn serve(mut service: HelmService, session: watch::Receiver<Option<HelmSession>>) {
    // Once: a chart may still be in use by the host before this one.
    static SWEPT: Once = Once::new();
    SWEPT.call_once(|| kd_core::helm::sweep(&service.charts));
    let mut running = JoinSet::new();
    while let Some((number, task)) = service.tasks.recv().await {
        while running.try_join_next().is_some() {}
        if matches!(task, HelmTask::Look) {
            // The page of a release asks once, when it opens: the answer waits for a session.
            let changes = Arc::clone(&service.changes);
            let mut session = session.clone();
            running.spawn(async move {
                if let Ok(session) = session.wait_for(Option::is_some).await
                    && let Some(session) = session.as_ref()
                {
                    changes.found(find_helm(&session.environment));
                }
            });
            continue;
        }
        let session = session.borrow().clone();
        if !service.changes.wants(number) {
            continue;
        }
        let work = Work {
            changes: Arc::clone(&service.changes),
            charts: service.charts.clone(),
            session,
        };
        let confirmed = matches!(task, HelmTask::Run(_));
        let handle = running.spawn(work.run(number, task));
        if !confirmed {
            service.changes.runs_as(number, handle);
        }
    }
}

struct Work {
    changes: Arc<Changes>,
    charts: PathBuf,
    session: Option<HelmSession>,
}

impl Work {
    async fn run(self, number: u64, task: HelmTask) {
        match task {
            HelmTask::Look => {}
            HelmTask::Edit { release, from } => {
                let read = self.edit(&release, from).await;
                self.changes.based(number, read);
            }
            HelmTask::Compare { release, from, to } => {
                let read = self.compare(&release, from, to).await;
                self.changes
                    .reviewed(number, read.map(|review| (review, None)));
            }
            HelmTask::Check(draft) => {
                let read = self.check(*draft).await;
                self.changes.reviewed(
                    number,
                    read.map(|(review, upgrade)| (review, Some(upgrade))),
                );
            }
            HelmTask::Versions { chart, update } => {
                let read = self.versions(&chart, update).await;
                self.changes.searched(number, read);
            }
            HelmTask::Run(confirmed) => match self.last_check(&confirmed).await {
                Ok(ready) => self.start(number, *confirmed, ready),
                Err(problem) => self.changes.not_sent(number, problem),
            },
        }
    }

    fn session(&self) -> Result<&HelmSession, ChangeProblem> {
        self.session.as_ref().ok_or(ChangeProblem::Offline)
    }

    /// `helm`, and the version it says it is.
    async fn helm(&self) -> Result<(Helm, HelmVersion), ChangeProblem> {
        if self.changes.helm().is_none() {
            let found = find_helm(&self.session()?.environment);
            self.changes.found(found.clone());
            found.map_err(|error| ChangeProblem::Unread {
                code: error.code(),
                params: Params::new(),
            })?;
        }
        let (helm, version) = self.changes.helm().ok_or(ChangeProblem::NoHelm)?;
        if let Some(version) = version {
            return Ok((helm, version));
        }
        // Any version answers this one.
        let any = HelmVersion { major: 3, minor: 0 };
        let args = Call::Version
            .args(any)
            .map_err(|_| ChangeProblem::BadName)?;
        let said = match helm.read(&args, None, VERSION_DEADLINE).await {
            HelmEnd::Ended {
                ok: true,
                output: Some(said),
                ..
            } => said,
            HelmEnd::TimedOut => return Err(ChangeProblem::TimedOut),
            _ => return Err(ChangeProblem::HelmUnusable),
        };
        let version = std::str::from_utf8(said.bytes())
            .ok()
            .and_then(HelmVersion::of)
            .ok_or(ChangeProblem::HelmUnusable)?;
        self.changes.has_version(version);
        Ok((helm, version))
    }

    /// `helm` and the release, once the context still leads to the cluster on screen: `helm`
    /// reads the kubeconfig by itself.
    async fn helm_in(
        &self,
        release: &ObjectKey,
    ) -> Result<(Helm, HelmVersion, Place), ChangeProblem> {
        let session = self.session()?;
        let (helm, version) = self.helm().await?;
        if setup::moved(&session.config, &session.target) {
            return Err(ChangeProblem::ContextMoved);
        }
        let place = Place {
            context: session.cluster.context.clone(),
            namespace: release.namespace.clone().unwrap_or_default(),
            release: release.name.clone(),
        };
        Ok((helm, version, place))
    }

    /// Why the Secrets of `release` could not be read. A refusal has the command that checks the
    /// right to `verb` them.
    fn unread(
        &self,
        verb: &str,
        release: &ObjectKey,
        (code, mut params): (Code, Params),
    ) -> ChangeProblem {
        if matches!(code, Code::RevealForbidden | Code::RbacForbidden)
            && let Some(session) = &self.session
        {
            let namespace = release.namespace.as_deref();
            add_can_i(
                &mut params,
                verb,
                "",
                "secrets",
                namespace,
                &session.cluster,
            );
        }
        ChangeProblem::Unread { code, params }
    }

    async fn edit(&self, release: &ObjectKey, from: u32) -> Result<Upgradable, ChangeProblem> {
        let transport = &*self.session()?.cluster.transport;
        kd_core::helm::read_upgradable(transport, release, from)
            .await
            .map_err(|failure| self.unread("get", release, failure))
    }

    async fn compare(
        &self,
        release: &ObjectKey,
        from: u32,
        to: u32,
    ) -> Result<ChangeReview, ChangeProblem> {
        let transport = &*self.session()?.cluster.transport;
        let (before, after) = tokio::try_join!(
            kd_core::helm::read_revision(transport, release, from),
            kd_core::helm::read_revision(transport, release, to),
        )
        .map_err(|failure| self.unread("get", release, failure))?;
        let namespace = release.namespace.clone().unwrap_or_default();
        let goal = ChangeGoal::Rollback { to };
        aside(move || kd_core::helm::review(&before, &after, goal, &namespace)).await
    }

    async fn check(&self, draft: Draft) -> Result<(ChangeReview, Upgrade), ChangeProblem> {
        let Draft {
            release,
            start,
            values,
            source,
        } = draft;
        let (helm, version, place) = self.helm_in(&release).await?;
        if !version.is_enough() {
            return Err(ChangeProblem::OldHelm(version.to_string()));
        }
        let charts = self.charts.clone();
        let folder = aside(move || PrivateFolder::new(&charts))
            .await?
            .map_err(|_| ChangeProblem::Disk)?;
        let folder = Arc::new(folder);
        let chart = freeze(&helm, version, &start, source, &folder).await?;
        let call = Call::DryRun {
            place: &place,
            chart: &chart,
        };
        let args = call.args(version).map_err(|_| ChangeProblem::BadName)?;
        let end = helm.read(&args, Some(&*values), DRY_RUN_DEADLINE).await;
        let output = output_of(end)?;
        let review = aside(move || {
            let after = kd_core::helm::simulated(output.bytes(), &release.name)
                .ok_or(ChangeProblem::BadAnswer)?;
            // `helm` counts from the latest revision it sees.
            if after.revision != start.revision.revision.saturating_add(1) {
                return Err(ChangeProblem::Changed);
            }
            let namespace = release.namespace.as_deref().unwrap_or_default();
            let before = &start.revision;
            Ok(kd_core::helm::review(
                before,
                &after,
                ChangeGoal::Upgrade,
                namespace,
            ))
        })
        .await??;
        let upgrade = Upgrade {
            chart,
            _folder: folder,
            values,
        };
        Ok((review, upgrade))
    }

    async fn versions(
        &self,
        chart: &str,
        update: bool,
    ) -> Result<Vec<ChartVersion>, ChangeProblem> {
        let (helm, version) = self.helm().await?;
        if update {
            let args = Call::UpdateRepositories
                .args(version)
                .map_err(|_| ChangeProblem::BadName)?;
            output_of(helm.read(&args, None, DOWNLOAD_DEADLINE).await)?;
        }
        let args = Call::Search { chart }
            .args(version)
            .map_err(|_| ChangeProblem::BadName)?;
        match output_of(helm.read(&args, None, SEARCH_DEADLINE).await) {
            Ok(output) => {
                kd_core::helm::chart_versions(output.bytes(), chart).ok_or(ChangeProblem::BadAnswer)
            }
            Err(ChangeProblem::Said(Some(said))) if said.expose().contains(NO_REPOSITORY) => {
                Ok(Vec::new())
            }
            Err(problem) => Err(problem),
        }
    }

    /// Checks a confirmed change once more, right before `helm` starts: the release has the
    /// revision that was shown, and nothing else changes it.
    async fn last_check(&self, confirmed: &Confirmed) -> Result<Ready, ChangeProblem> {
        let (helm, version, place) = self.helm_in(&confirmed.release).await?;
        let transport = &*self.session()?.cluster.transport;
        latest_is(
            kd_core::helm::fetch_release(transport, &confirmed.release).await,
            confirmed.from,
            |failure| self.unread("list", &confirmed.release, failure),
        )?;
        let call = match (&confirmed.upgrade, confirmed.goal) {
            (Some(upgrade), ChangeGoal::Upgrade) => {
                if !upgrade.chart.is_file() {
                    return Err(ChangeProblem::Disk);
                }
                Call::Upgrade {
                    place: &place,
                    chart: &upgrade.chart,
                    revert: confirmed.revert,
                }
            }
            (None, ChangeGoal::Rollback { to }) => Call::Rollback { place: &place, to },
            _ => return Err(ChangeProblem::BadAnswer),
        };
        let args = call.args(version).map_err(|_| ChangeProblem::BadName)?;
        Ok(Ready {
            helm,
            args,
            context: place.context,
        })
    }

    fn start(&self, number: u64, confirmed: Confirmed, ready: Ready) {
        self.changes.starts(number);
        if confirmed.stop.is_asked() {
            self.changes.ended(number, OperationState::Stopped);
            return;
        }
        log_start(&ready.context, number, &confirmed);
        let changes = Arc::clone(&self.changes);
        let run = move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build();
            let end = match runtime {
                Ok(runtime) => runtime.block_on(change(&confirmed, &ready)),
                Err(_) => failed(ChangeProblem::HelmUnusable),
            };
            changes.ended(number, end);
        };
        let thread = std::thread::Builder::new()
            .name("kd-helm".to_string())
            .spawn(run);
        if thread.is_err() {
            self.changes
                .ended(number, failed(ChangeProblem::HelmUnusable));
        }
    }
}

/// What starts once the last check passed.
struct Ready {
    helm: Helm,
    args: Vec<std::ffi::OsString>,
    context: String,
}

/// Runs a confirmed change to its end.
async fn change(confirmed: &Confirmed, ready: &Ready) -> OperationState {
    let values = confirmed.upgrade.as_ref().map(|upgrade| &*upgrade.values);
    let end = ready
        .helm
        .change(&ready.args, values, &confirmed.stop)
        .await;
    match end {
        HelmEnd::Ended { ok: true, .. } => OperationState::Done,
        HelmEnd::Ended { .. } if confirmed.stop.is_asked() => OperationState::Stopped,
        HelmEnd::Ended { said, .. } => OperationState::Failed {
            reverted: said
                .as_ref()
                .is_some_and(|said| said.expose().contains(REVERTED)),
            problem: ChangeProblem::Said(said),
        },
        HelmEnd::NotStarted | HelmEnd::TimedOut => failed(ChangeProblem::HelmUnusable),
    }
}

fn failed(problem: ChangeProblem) -> OperationState {
    OperationState::Failed {
        problem,
        reverted: false,
    }
}

/// Whether the latest revision of a release is still `from`, with no operation under way.
/// `unread`: what a read that failed is.
fn latest_is(
    read: ObjectOutcome,
    from: u32,
    unread: impl Fn((Code, Params)) -> ChangeProblem,
) -> Result<(), ChangeProblem> {
    let release: Option<ReleaseSummary> = match read {
        ObjectOutcome::Found(object) => kd_core::helm::summary_of(&object),
        ObjectOutcome::Absent => return Err(ChangeProblem::Changed),
        ObjectOutcome::Forbidden(params) => return Err(unread((Code::RbacForbidden, params))),
        ObjectOutcome::Failed(code, params) => return Err(unread((code, params))),
    };
    let release = release.ok_or(ChangeProblem::BadAnswer)?;
    let latest = release.history.first().ok_or(ChangeProblem::Changed)?;
    if latest.revision != from {
        return Err(ChangeProblem::Changed);
    }
    if latest.status.starts_with("pending-") || latest.status == "uninstalling" {
        return Err(ChangeProblem::Pending);
    }
    Ok(())
}

/// Puts the chart of `source` in `folder`, as one file: what is simulated is what is applied,
/// even if a repository or a folder changes meanwhile.
async fn freeze(
    helm: &Helm,
    version: HelmVersion,
    start: &Arc<Upgradable>,
    source: ChartSource,
    folder: &Arc<PrivateFolder>,
) -> Result<PathBuf, ChangeProblem> {
    let (folder, start) = (Arc::clone(folder), Arc::clone(start));
    let (from, wanted) = match source {
        ChartSource::Kept => {
            match &start.base.kept {
                KeptChart::Whole => {}
                KeptChart::Depends(names) => return Err(ChangeProblem::Incomplete(names.clone())),
                KeptChart::Unreadable => return Err(ChangeProblem::BadChart),
            }
            return aside(move || {
                let chart = start.chart.as_ref().ok_or(ChangeProblem::BadChart)?;
                folder.write(chart.bytes()).map_err(|_| ChangeProblem::Disk)
            })
            .await?;
        }
        ChartSource::Local(path) if path.is_dir() => {
            let call = Call::Package {
                chart: &path,
                folder: folder.path(),
            };
            let args = call.args(version).map_err(|_| ChangeProblem::BadName)?;
            output_of(helm.read(&args, None, PACKAGE_DEADLINE).await)?;
            return folder.archive().ok_or(ChangeProblem::BadAnswer);
        }
        ChartSource::Local(path) => {
            return aside(move || {
                if !path.is_file() {
                    return Err(ChangeProblem::BadChart);
                }
                folder.copy(&path).map_err(|_| ChangeProblem::Disk)
            })
            .await?;
        }
        ChartSource::Repository { chart, version } => (Remote::Named(chart), version),
        ChartSource::Address { reference, version } => {
            (remote_at(&reference, &start.base.chart.name)?, version)
        }
    };
    let call = Call::Pull {
        from: &from,
        version: wanted.trim(),
        folder: folder.path(),
    };
    let args = call.args(version).map_err(|_| ChangeProblem::BadName)?;
    output_of(helm.read(&args, None, DOWNLOAD_DEADLINE).await)?;
    folder.archive().ok_or(ChangeProblem::BadAnswer)
}

/// The chart at an address typed by hand: an `oci://` reference, the URL of a `.tgz`, or the
/// URL of a repository, where the chart has the name of the one in place.
///
/// An address with a password in it is refused: it would be in an argument of `helm`, that
/// every program of this computer can read.
fn remote_at(reference: &str, chart: &str) -> Result<Remote, ChangeProblem> {
    let reference = reference.trim();
    let (scheme, rest) = reference.split_once("://").ok_or(ChangeProblem::BadChart)?;
    if rest.is_empty() || reference.contains(|letter: char| letter.is_whitespace()) {
        return Err(ChangeProblem::BadChart);
    }
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if host.contains('@') {
        return Err(ChangeProblem::PasswordInAddress);
    }
    let path = rest.split(['?', '#']).next().unwrap_or_default();
    match scheme {
        "oci" => Ok(Remote::Named(reference.to_string())),
        "http" | "https" if path.ends_with(".tgz") => Ok(Remote::Named(reference.to_string())),
        "http" | "https" => Ok(Remote::In {
            chart: chart.to_string(),
            url: reference.to_string(),
        }),
        _ => Err(ChangeProblem::BadChart),
    }
}

/// The stdout of a `helm` that ended well, else why there is none.
fn output_of(end: HelmEnd) -> Result<Output, ChangeProblem> {
    match end {
        HelmEnd::Ended {
            ok: true,
            output: Some(output),
            ..
        } => Ok(output),
        HelmEnd::Ended { ok: true, .. } => Err(ChangeProblem::BadAnswer),
        HelmEnd::Ended { said, .. } => Err(ChangeProblem::Said(said)),
        HelmEnd::NotStarted => Err(ChangeProblem::HelmUnusable),
        HelmEnd::TimedOut => Err(ChangeProblem::TimedOut),
    }
}

/// Runs what takes time without waiting for the network, off the thread of the I/O.
async fn aside<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, ChangeProblem> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| ChangeProblem::BadAnswer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_a_registry_an_archive_or_a_repository() {
        let named = |address: &str| Ok(Remote::Named(address.to_string()));
        let oci = "oci://registry.example.com/charts/web";
        assert_eq!(remote_at(&format!(" {oci} "), "web"), named(oci));
        let archive = "https://charts.example.com/web-4.3.0.tgz?download=1";
        assert_eq!(remote_at(archive, "web"), named(archive));
        assert_eq!(
            remote_at("https://charts.example.com/stable", "web"),
            Ok(Remote::In {
                chart: "web".to_string(),
                url: "https://charts.example.com/stable".to_string(),
            })
        );
        for refused in [
            "",
            "web",
            "bitnami/web",
            "https://",
            "file:///etc",
            "https://a b",
        ] {
            assert_eq!(
                remote_at(refused, "web"),
                Err(ChangeProblem::BadChart),
                "{refused}"
            );
        }
        for told in [
            "https://me:secret@charts.example.com",
            "oci://me@registry/web",
        ] {
            assert_eq!(
                remote_at(told, "web"),
                Err(ChangeProblem::PasswordInAddress),
                "{told}"
            );
        }
    }
}
