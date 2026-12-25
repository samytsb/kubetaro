//! Upgrading a Helm release and rolling it back, for the page of a release: what a UI needs
//! to prepare a change, to see what it does, and to follow it once `helm` runs.
//!
//! Preparing reads the cluster and changes nothing. Running needs the popup of
//! [`kd_api::protected`]: [`ReleaseChanges::prepared`] is what it shows, and the host runs the
//! change once it is confirmed. **Nothing in this module can change a release.**
//!
//! The values of a release hold passwords, and `helm` can repeat them. They are in no command,
//! event, log, file of the app or report, and the assistant has no way to read them: they go
//! from this handle to the stdin of `helm`, and from its answer to the screen
//! ([`kd_api::helm_change`]).

use std::sync::Arc;
use std::time::Duration;

use kd_api::ObjectKey;
use kd_api::helm_change::{
    ChangeFacts, ChangeId, ChangeView, ChartSource, ChartVersions, HelmProgram, ReleaseOperation,
};

use crate::helm_changes::Changes;

/// How long the app waits before it quits for `helm` to end: asked to stop, it still writes
/// what became of the release.
pub const QUIT_WAIT: Duration = Duration::from_secs(10);

/// The changes of the releases of one host. Cloned, it is the same handle.
#[derive(Clone, Default)]
pub struct ReleaseChanges(pub(crate) Arc<Changes>);

impl PartialEq for ReleaseChanges {
    /// Whether it is the handle of the same host.
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl std::fmt::Debug for ReleaseChanges {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("ReleaseChanges")
    }
}

impl ReleaseChanges {
    /// Looks for `helm` on this computer: when the page of a release opens, since the user may
    /// just have installed it.
    pub fn look(&self) {
        self.0.look();
    }

    /// Whether there is a `helm` on this computer.
    pub fn program(&self) -> HelmProgram {
        self.0.program()
    }

    /// Reads `from`, the latest revision of `release`, to edit its values and its chart. It
    /// takes the place of the change being prepared.
    pub fn edit(&self, release: &ObjectKey, from: u32) {
        self.0.edit(release, from);
    }

    /// Reads what going back from `from`, the latest revision of `release`, to `to` changes.
    pub fn compare(&self, release: &ObjectKey, from: u32, to: u32) {
        self.0.compare(release, from, to);
    }

    /// Has `helm` simulate the upgrade being edited, with `values`, the whole text of the
    /// editor, and the chart `source`.
    pub fn check(&self, values: String, source: ChartSource) {
        self.0.check(values, source);
    }

    /// Goes back to the editor: stops the simulation, or forgets what it said.
    pub fn back(&self) {
        self.0.back();
    }

    /// The change being prepared.
    pub fn view(&self) -> Option<ChangeView> {
        self.0.view()
    }

    /// Forgets the change being prepared. One that was confirmed goes on.
    pub fn forget(&self) {
        self.0.forget();
    }

    /// Asks `helm` for the versions of the chart of the release being edited, in the
    /// repositories it knows; `update`: after it read their list again, on the network.
    pub fn read_versions(&self, update: bool) {
        self.0.read_versions(update);
    }

    /// Those versions.
    pub fn versions(&self) -> ChartVersions {
        self.0.versions()
    }

    /// What the popup of the change `number` says; `None` when it is no longer the one
    /// prepared.
    pub fn prepared(&self, number: ChangeId) -> Option<ChangeFacts> {
        self.0.prepared(number)
    }

    /// The changes that run, and the last one of each release until it is closed.
    pub fn operations(&self) -> Vec<ReleaseOperation> {
        self.0.operations()
    }

    /// The one of `release`.
    pub fn operation(&self, release: &ObjectKey) -> Option<ReleaseOperation> {
        self.operations()
            .into_iter()
            .find(|operation| operation.release == *release)
    }

    /// The changes that `helm` makes now: opening another context asks first.
    pub fn running(&self) -> Vec<ReleaseOperation> {
        let mut operations = self.operations();
        operations.retain(ReleaseOperation::runs);
        operations
    }

    /// Asks `helm` to stop the upgrade of `release`, if it can be.
    pub fn stop(&self, release: &ObjectKey) {
        self.0.stop(release);
    }

    /// Forgets the change `number`, once it ended.
    pub fn close(&self, number: ChangeId) {
        self.0.close(number);
    }
}

/// Whether `helm` changes a release now, in the context on screen or in one left before:
/// quitting asks first.
pub fn any_runs() -> bool {
    crate::helm_changes::any_runs()
}

/// Asks the upgrades that run to stop because the app quits. The app then waits for
/// [`any_runs`] to say no, for [`QUIT_WAIT`] at most: `helm` is never killed, which would
/// leave a release locked.
pub fn stop_to_quit() {
    crate::helm_changes::stop_every_one();
}

#[cfg(any(test, feature = "testkit"))]
impl ReleaseChanges {
    /// Shows `program` as if it had been looked for.
    pub fn draw_program(&self, program: HelmProgram) {
        self.0.draw(|state| state.program = program);
    }

    /// Shows `view` as the change being prepared.
    pub fn draw_view(&self, view: ChangeView) {
        self.0.draw(|state| state.view = Some(view));
    }

    /// Shows `versions` as if `helm` had found them.
    pub fn draw_versions(&self, versions: ChartVersions) {
        self.0.draw(|state| state.versions = versions);
    }

    /// Shows `operation` as if it ran.
    pub fn draw_operation(&self, operation: ReleaseOperation) {
        self.0.draw_operation(operation);
    }
}
