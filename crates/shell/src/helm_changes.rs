//! The changes of the releases, between three threads: the UI prepares one and draws it, the
//! engine thread lets a confirmed one go (`crate::protected`), the I/O thread reads the
//! cluster and runs `helm` (`crate::live_runtime`). Private; the UI has
//! [`crate::release_changes::ReleaseChanges`].
//!
//! - **One change is prepared at a time**, the one on screen. It has a number, another one at
//!   each step: an answer for an older one is dropped.
//! - **One change runs at a time for each release.** It has left the screen: it goes on when
//!   the page is left, when the connection is lost, and when another context opens.
//! - A change that is confirmed is checked once more before `helm` starts. When that check
//!   says no, nothing was sent, and the editor comes back with its text.
//!
//! The values never pass through the commands, the events or the views of the host. The log
//! says that a change started and how it ended, with the context, the release and the numbers
//! of its revisions: never a chart, a path, nor what `helm` said.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use kd_api::ObjectKey;
use kd_api::helm_change::{
    ChangeFacts, ChangeGoal, ChangeId, ChangeProblem, ChangeReview, ChangeStep, ChangeView,
    ChartSource, ChartVersions, HelmProgram, MAX_VALUES_BYTES, OperationState, ReleaseOperation,
    UpgradeBase,
};
use kd_api::text::log_safe;
use kd_core::exec_script::ExecScriptError;
use kd_core::helm::{Helm, HelmVersion, PrivateFolder, Stop, Upgradable, second_document};
use secrecy::SecretString;
use tokio::sync::mpsc;
use tokio::task::AbortHandle;

use crate::clock::system_now;
use crate::host::Waker;

/// The next number of a change or of a search: never given twice.
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn next_id() -> u64 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

/// The hosts whose `helm` started, until each ended: the one of a context that was left goes
/// on, and the app waits for it too before it quits.
static STARTED: Mutex<Vec<Weak<Changes>>> = Mutex::new(Vec::new());

/// Every host whose `helm` changes a release now.
fn started() -> Vec<Arc<Changes>> {
    let mut started = STARTED.lock().unwrap_or_else(PoisonError::into_inner);
    let running: Vec<Arc<Changes>> = started
        .iter()
        .filter_map(Weak::upgrade)
        .filter(|changes| changes.runs())
        .collect();
    *started = running.iter().map(Arc::downgrade).collect();
    running
}

/// Whether `helm` changes a release now, in this context or in one left before.
pub(crate) fn any_runs() -> bool {
    !started().is_empty()
}

/// Asks every upgrade that runs to stop.
pub(crate) fn stop_every_one() {
    for changes in started() {
        changes.stop_all();
    }
}

/// `helm` of `changes` starts.
fn started_by(changes: &Arc<Changes>) {
    let mut started = STARTED.lock().unwrap_or_else(PoisonError::into_inner);
    if !started
        .iter()
        .any(|known| known.as_ptr() == Arc::as_ptr(changes))
    {
        started.push(Arc::downgrade(changes));
    }
}

/// What the I/O thread is asked.
pub(crate) enum HelmTask {
    /// Look for `helm` again: the user may just have installed it.
    Look,
    /// Read the latest revision of a release, to edit it.
    Edit { release: ObjectKey, from: u32 },
    /// Read two revisions of a release, to compare them.
    Compare {
        release: ObjectKey,
        from: u32,
        to: u32,
    },
    /// Simulate an upgrade.
    Check(Box<Draft>),
    /// Find the versions of a chart, after `helm` read its repositories again (`update`).
    Versions { chart: String, update: bool },
    /// Check a confirmed change once more, then run it.
    Run(Box<Confirmed>),
}

/// An upgrade to simulate.
pub(crate) struct Draft {
    pub(crate) release: ObjectKey,
    pub(crate) start: Arc<Upgradable>,
    pub(crate) values: Arc<SecretString>,
    pub(crate) source: ChartSource,
}

/// What `helm` needs to upgrade a release: exactly what it simulated.
#[derive(Clone)]
pub(crate) struct Upgrade {
    /// The chart, in its folder: removed with the last clone.
    pub(crate) chart: PathBuf,
    pub(crate) _folder: Arc<PrivateFolder>,
    pub(crate) values: Arc<SecretString>,
}

/// A change that was confirmed.
pub(crate) struct Confirmed {
    pub(crate) release: ObjectKey,
    pub(crate) goal: ChangeGoal,
    pub(crate) from: u32,
    /// `None` for a roll back.
    pub(crate) upgrade: Option<Upgrade>,
    /// Put the revision before it back if the upgrade fails.
    pub(crate) revert: bool,
    pub(crate) stop: Stop,
}

/// What a UI sees, and what it takes to go on.
#[derive(Default)]
pub(crate) struct State {
    pub(crate) program: HelmProgram,
    helm: Option<Helm>,
    version: Option<HelmVersion>,
    /// The change being prepared.
    pub(crate) view: Option<ChangeView>,
    /// What its editor started from.
    start: Option<Arc<Upgradable>>,
    /// What was simulated, to run once confirmed.
    upgrade: Option<Upgrade>,
    /// What reads or simulates it.
    work: Option<AbortHandle>,
    pub(crate) versions: ChartVersions,
    /// The number of the search of the versions, and what does it.
    search: Option<(u64, Option<AbortHandle>)>,
    /// One change for each release: the one that runs, or the last one.
    operations: BTreeMap<ObjectKey, (ReleaseOperation, Stop)>,
}

/// The changes of the releases of one host.
#[derive(Default)]
pub(crate) struct Changes {
    state: Mutex<State>,
    /// Told when a UI has something to draw.
    waker: Option<Waker>,
    /// The I/O thread; none in the tests of a UI.
    tasks: Option<mpsc::UnboundedSender<(u64, HelmTask)>>,
}

impl Changes {
    pub(crate) fn new(
        waker: Option<Waker>,
        tasks: mpsc::UnboundedSender<(u64, HelmTask)>,
    ) -> Changes {
        Changes {
            state: Mutex::default(),
            waker,
            tasks: Some(tasks),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wake(&self) {
        if let Some(waker) = &self.waker {
            waker();
        }
    }

    fn ask(&self, number: u64, task: HelmTask) {
        if let Some(tasks) = &self.tasks {
            let _ = tasks.send((number, task));
        }
        self.wake();
    }

    // ------------------------------------------------------------ the program

    pub(crate) fn program(&self) -> HelmProgram {
        self.lock().program
    }

    /// Looks for `helm`, unless a change that runs already found it.
    pub(crate) fn look(&self) {
        if let Some(tasks) = &self.tasks {
            let _ = tasks.send((0, HelmTask::Look));
        }
    }

    /// `helm` is the program found on this computer, if any. One that cannot be given the
    /// kubeconfig files is there all the same: the next change looks again, and says why.
    pub(crate) fn found(&self, helm: Result<Option<Helm>, ExecScriptError>) {
        {
            let mut state = self.lock();
            state.program = match helm {
                Ok(Some(_)) | Err(_) => HelmProgram::Found,
                Ok(None) => HelmProgram::Missing,
            };
            state.helm = helm.ok().flatten();
            state.version = None;
        }
        self.wake();
    }

    /// The program, and its version once it said it.
    pub(crate) fn helm(&self) -> Option<(Helm, Option<HelmVersion>)> {
        let state = self.lock();
        Some((state.helm.clone()?, state.version))
    }

    pub(crate) fn has_version(&self, version: HelmVersion) {
        self.lock().version = Some(version);
    }

    // ------------------------------------------------------------ the change being prepared

    pub(crate) fn edit(&self, release: &ObjectKey, from: u32) {
        let number = self.lock().open(release, from, ChangeGoal::Upgrade);
        let release = release.clone();
        self.ask(number, HelmTask::Edit { release, from });
    }

    pub(crate) fn compare(&self, release: &ObjectKey, from: u32, to: u32) {
        let number = self.lock().open(release, from, ChangeGoal::Rollback { to });
        let release = release.clone();
        self.ask(number, HelmTask::Compare { release, from, to });
    }

    pub(crate) fn check(&self, values: String, source: ChartSource) {
        // Wiped, whatever happens to it.
        let values = Arc::new(SecretString::from(values));
        let (number, task) = {
            use secrecy::ExposeSecret;
            let mut state = self.lock();
            let Some(start) = state.start.clone() else {
                return;
            };
            let Some(view) = state.view.as_mut() else {
                return;
            };
            if !matches!(view.step, ChangeStep::Editing { .. }) {
                return;
            }
            let text = values.expose_secret();
            let problem = if text.len() > MAX_VALUES_BYTES {
                Some(ChangeProblem::ValuesTooLarge)
            } else {
                second_document(text).map(ChangeProblem::SecondDocument)
            };
            if problem.is_some() {
                view.step = ChangeStep::Editing { problem };
                drop(state);
                self.wake();
                return;
            }
            view.id = next_id();
            view.step = ChangeStep::Checking;
            let draft = Draft {
                release: view.release.clone(),
                start,
                values,
                source,
            };
            (view.id, HelmTask::Check(Box::new(draft)))
        };
        self.ask(number, task);
    }

    pub(crate) fn back(&self) {
        {
            let mut state = self.lock();
            if state.start.is_none() {
                return;
            }
            let Some(view) = state.view.as_mut() else {
                return;
            };
            if !matches!(view.step, ChangeStep::Checking | ChangeStep::Reviewed(_)) {
                return;
            }
            // A popup of the number before is no longer the one prepared.
            view.id = next_id();
            view.step = ChangeStep::Editing { problem: None };
            state.upgrade = None;
            state.end_work();
        }
        self.wake();
    }

    pub(crate) fn view(&self) -> Option<ChangeView> {
        self.lock().view.clone()
    }

    pub(crate) fn forget(&self) {
        self.lock().forget();
        self.wake();
    }

    pub(crate) fn prepared(&self, number: ChangeId) -> Option<ChangeFacts> {
        let state = self.lock();
        let view = state.view.as_ref().filter(|view| view.id == number)?;
        let review = view.review()?;
        Some(ChangeFacts {
            goal: view.goal,
            from: view.from,
            to: view.from.saturating_add(1),
            chart_before: review.chart_before.clone(),
            chart_after: review.chart_after.clone(),
            counts: review.counts(),
            hooks: review.hooks.clone(),
            flux: review.flux,
        })
    }

    /// The latest revision was read, to be edited.
    pub(crate) fn based(&self, number: u64, read: Result<Upgradable, ChangeProblem>) {
        self.answer(number, |state, view| {
            view.step = match read {
                Ok(start) => {
                    view.base = Some(Arc::new(UpgradeBase::clone(&start.base)));
                    state.start = Some(Arc::new(start));
                    ChangeStep::Editing { problem: None }
                }
                Err(problem) => ChangeStep::Failed(problem),
            };
        });
    }

    /// What the change does is known; `upgrade`: what was simulated.
    pub(crate) fn reviewed(
        &self,
        number: u64,
        read: Result<(ChangeReview, Option<Upgrade>), ChangeProblem>,
    ) {
        self.answer(number, |state, view| match read {
            Ok((review, upgrade)) => {
                view.step = ChangeStep::Reviewed(Arc::new(review));
                state.upgrade = upgrade;
            }
            Err(problem) => view.step = refused(view.goal, problem),
        });
    }

    /// Takes an answer for the change `number`, unless it left the screen.
    fn answer(&self, number: u64, take: impl FnOnce(&mut State, &mut ChangeView)) {
        {
            let mut state = self.lock();
            let Some(mut view) = state.view.take_if(|view| view.id == number) else {
                return;
            };
            state.work = None;
            take(&mut state, &mut view);
            state.view = Some(view);
        }
        self.wake();
    }

    // ------------------------------------------------------------ the versions of a chart

    pub(crate) fn read_versions(&self, update: bool) {
        let (number, chart) = {
            let mut state = self.lock();
            let Some(chart) = state
                .start
                .as_ref()
                .map(|start| start.base.chart.name.clone())
            else {
                return;
            };
            state.end_search();
            let number = next_id();
            state.search = Some((number, None));
            state.versions.reads = true;
            state.versions.problem = None;
            (number, chart)
        };
        self.ask(number, HelmTask::Versions { chart, update });
    }

    pub(crate) fn versions(&self) -> ChartVersions {
        self.lock().versions.clone()
    }

    /// The search `number` ended.
    pub(crate) fn searched(
        &self,
        number: u64,
        read: Result<Vec<kd_api::helm_change::ChartVersion>, ChangeProblem>,
    ) {
        {
            let mut state = self.lock();
            if state
                .search
                .take_if(|(asked, _)| *asked == number)
                .is_none()
            {
                return;
            }
            state.versions.reads = false;
            match read {
                Ok(found) => state.versions.found = Some(found.into()),
                // The ones found before stay.
                Err(problem) => state.versions.problem = Some(problem),
            }
        }
        self.wake();
    }

    // ------------------------------------------------------------ the changes that run

    /// The popup of the change `number` of `release` was confirmed: it goes, checked once
    /// more. `false`: it is no longer the one prepared, or another one runs, and nothing is
    /// sent.
    pub(crate) fn confirm(&self, number: ChangeId, release: &ObjectKey, revert: bool) -> bool {
        let confirmed = {
            let mut state = self.lock();
            if state.runs(release) {
                return false;
            }
            let upgrade = state.upgrade.clone();
            let Some(view) = state
                .view
                .as_mut()
                .filter(|view| view.id == number && view.release == *release)
                .filter(|view| view.review().is_some())
            else {
                return false;
            };
            if view.goal == ChangeGoal::Upgrade && upgrade.is_none() {
                return false;
            }
            view.step = ChangeStep::Sending;
            let stop = Stop::default();
            let operation = ReleaseOperation {
                id: number,
                release: release.clone(),
                goal: view.goal,
                from: view.from,
                to: view.from.saturating_add(1),
                started_at: system_now(),
                state: OperationState::Running,
            };
            let confirmed = Confirmed {
                release: release.clone(),
                goal: view.goal,
                from: view.from,
                upgrade,
                revert,
                stop: stop.clone(),
            };
            state.upgrade = None;
            state.operations.insert(release.clone(), (operation, stop));
            confirmed
        };
        self.ask(number, HelmTask::Run(Box::new(confirmed)));
        true
    }

    /// The last check passed: `helm` starts, and the page of the release shows it.
    pub(crate) fn starts(self: &Arc<Self>, number: ChangeId) {
        started_by(self);
        {
            let mut state = self.lock();
            if state.view.as_ref().is_some_and(|view| view.id == number) {
                state.forget();
            }
        }
        self.wake();
    }

    /// The last check said no: nothing was sent. The editor says why, when it is still there.
    pub(crate) fn not_sent(&self, number: ChangeId, problem: ChangeProblem) {
        {
            let mut state = self.lock();
            let state = &mut *state;
            match state.view.as_mut().filter(|view| view.id == number) {
                Some(view) => {
                    view.id = next_id();
                    view.step = refused(view.goal, problem);
                    state
                        .operations
                        .retain(|_, (operation, _)| operation.id != number);
                }
                None => state.end(
                    number,
                    OperationState::Failed {
                        problem,
                        reverted: false,
                    },
                ),
            }
        }
        self.wake();
    }

    /// `helm` ended.
    pub(crate) fn ended(&self, number: ChangeId, end: OperationState) {
        tracing::info!(id = number, end = end_name(&end), "helm change ended");
        self.lock().end(number, end);
        self.wake();
    }

    pub(crate) fn operations(&self) -> Vec<ReleaseOperation> {
        let state = self.lock();
        let operations = state.operations.values();
        operations.map(|(operation, _)| operation.clone()).collect()
    }

    pub(crate) fn runs(&self) -> bool {
        let state = self.lock();
        state
            .operations
            .values()
            .any(|(operation, _)| operation.runs())
    }

    pub(crate) fn stop(&self, release: &ObjectKey) {
        {
            let mut state = self.lock();
            let Some((operation, stop)) = state.operations.get_mut(release) else {
                return;
            };
            ask_to_stop(operation, stop);
        }
        self.wake();
    }

    pub(crate) fn close(&self, number: ChangeId) {
        self.lock()
            .operations
            .retain(|_, (operation, _)| operation.id != number || operation.runs());
        self.wake();
    }

    /// Asks every upgrade that runs to stop.
    pub(crate) fn stop_all(&self) {
        for (operation, stop) in self.lock().operations.values_mut() {
            ask_to_stop(operation, stop);
        }
    }

    // ------------------------------------------------------------ the I/O thread

    /// Whether the I/O thread still has something to do for `number`.
    pub(crate) fn wants(&self, number: u64) -> bool {
        let state = self.lock();
        state.view.as_ref().is_some_and(|view| view.id == number)
            || state
                .search
                .as_ref()
                .is_some_and(|(asked, _)| *asked == number)
            || state
                .operations
                .values()
                .any(|(operation, _)| operation.id == number)
    }

    /// The task that reads or simulates for `number`: dropped if it was left meanwhile. The
    /// one of a confirmed change is never kept here: nothing drops it.
    pub(crate) fn runs_as(&self, number: u64, task: AbortHandle) {
        let mut state = self.lock();
        let state = &mut *state;
        if state
            .view
            .as_ref()
            .is_some_and(|view| view.id == number && view.works())
        {
            state.work = Some(task);
        } else if let Some((_, doing)) = state.search.as_mut().filter(|(asked, _)| *asked == number)
        {
            *doing = Some(task);
        } else {
            task.abort();
        }
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn draw(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.lock());
        self.wake();
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn draw_operation(&self, operation: ReleaseOperation) {
        self.draw(|state| {
            let release = operation.release.clone();
            state
                .operations
                .insert(release, (operation, Stop::default()));
        });
    }
}

impl State {
    /// Shows a new change of `release` as being read; returns its number.
    fn open(&mut self, release: &ObjectKey, from: u32, goal: ChangeGoal) -> u64 {
        self.forget();
        let id = next_id();
        self.view = Some(ChangeView {
            id,
            release: release.clone(),
            from,
            goal,
            base: None,
            step: ChangeStep::Reading,
        });
        id
    }

    /// Forgets the change being prepared, with its chart and its values.
    fn forget(&mut self) {
        self.view = None;
        self.start = None;
        self.upgrade = None;
        self.end_work();
        self.end_search();
        self.versions = ChartVersions::default();
    }

    fn end_work(&mut self) {
        if let Some(work) = self.work.take() {
            work.abort();
        }
    }

    fn end_search(&mut self) {
        if let Some((_, Some(search))) = self.search.take() {
            search.abort();
        }
    }

    fn runs(&self, release: &ObjectKey) -> bool {
        self.operations
            .get(release)
            .is_some_and(|(operation, _)| operation.runs())
    }

    fn end(&mut self, number: ChangeId, end: OperationState) {
        let ended = self
            .operations
            .values_mut()
            .find(|(operation, _)| operation.id == number && operation.runs());
        if let Some((operation, _)) = ended {
            operation.state = end;
        }
    }
}

/// Where a change that cannot go on stays: an upgrade is still in its editor.
fn refused(goal: ChangeGoal, problem: ChangeProblem) -> ChangeStep {
    match goal {
        ChangeGoal::Upgrade => ChangeStep::Editing {
            problem: Some(problem),
        },
        ChangeGoal::Rollback { .. } => ChangeStep::Failed(problem),
    }
}

fn ask_to_stop(operation: &mut ReleaseOperation, stop: &Stop) {
    if operation.can_stop() {
        operation.state = OperationState::Stopping;
        stop.ask();
    }
}

/// The log line of a change that starts in `context`.
pub(crate) fn log_start(context: &str, number: ChangeId, confirmed: &Confirmed) {
    let (goal, to) = match confirmed.goal {
        ChangeGoal::Upgrade => ("upgrade", confirmed.from.saturating_add(1)),
        ChangeGoal::Rollback { to } => ("rollback", to),
    };
    tracing::info!(
        id = number,
        context = %log_safe(context),
        namespace = %log_safe(confirmed.release.namespace.as_deref().unwrap_or_default()),
        release = %log_safe(&confirmed.release.name),
        goal,
        from = confirmed.from,
        to,
        "helm change started"
    );
}

fn end_name(end: &OperationState) -> &'static str {
    match end {
        OperationState::Running | OperationState::Stopping => "running",
        OperationState::Done => "done",
        OperationState::Stopped => "stopped",
        OperationState::Failed { reverted: true, .. } => "failed_and_reverted",
        OperationState::Failed { .. } => "failed",
    }
}
