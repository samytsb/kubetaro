//! The shells the app opens in a container, for its panel: what a UI needs to list them,
//! draw them and type in them.
//!
//! A shell opens only through the confirmation of [`kd_api::protected`]: the UI asks for an
//! exec, the host shows what it will do, and [`kd_api::Command::OpenShell`] opens it here.
//! Nothing in this module can open one.
//!
//! What a shell shows and what is typed in it stay in the memory of the app: they are in no
//! command, event, log, file or report, and the assistant has no way to read them. The
//! screen and the lines above it are forgotten when its tab is closed, when the context
//! changes and when the app quits.

use std::sync::Arc;

use kd_api::pod_shell::{ShellId, ShellSummary, TerminalPoint, TerminalSize, TerminalView};

use crate::shell_sessions::Sessions;

/// The shells of one host. Cloned, it is the same list.
#[derive(Clone, Debug, Default)]
pub struct PodShells(pub(crate) Arc<Sessions>);

impl PartialEq for PodShells {
    /// Whether it is the list of the same host.
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl PodShells {
    /// Calls `waker`, from another thread, each time a terminal shows something new: often,
    /// so it must only take note. A shell that opens or ends wakes the host waker instead.
    pub fn watch(&self, waker: impl Fn() + Send + Sync + 'static) {
        self.0.watch_screen(Arc::new(waker));
    }

    /// Every shell, in the order they were opened: the tabs of the panel.
    pub fn list(&self) -> Vec<ShellSummary> {
        self.0.list()
    }

    /// How many shells run (one that ended keeps its tab, and is not counted).
    pub fn running(&self) -> usize {
        self.0.running()
    }

    /// The part of the terminal of `id` on screen, from the line `top`, or its end
    /// (`None`). `None` when there is no such shell.
    pub fn view(&self, id: ShellId, top: Option<u64>) -> Option<TerminalView> {
        self.0.view(id, top)
    }

    /// The text between two places of the terminal of `id`, for the clipboard.
    pub fn text(&self, id: ShellId, from: TerminalPoint, to: TerminalPoint) -> String {
        self.0.text(id, from, to)
    }

    /// Types `bytes` in the shell `id`; nothing once it ended.
    pub fn send(&self, id: ShellId, bytes: Vec<u8>) {
        self.0.send(id, bytes);
    }

    /// The panel has another size: every terminal takes it, and its program is told.
    pub fn resize(&self, size: TerminalSize) {
        self.0.resize(size);
    }

    /// Closes the shell `id`, running or not, and forgets what it showed.
    pub fn close(&self, id: ShellId) {
        self.0.close(id);
    }

    /// Closes every shell; returns how many ran.
    pub fn close_all(&self) -> usize {
        self.0.close_all()
    }
}

/// A shell with nobody behind it, for the tests of a UI: the test writes what the program
/// would, and reads what is typed.
#[cfg(any(test, feature = "testkit"))]
pub struct DrawnShell {
    /// Its number.
    pub id: ShellId,
    shells: PodShells,
    opened: crate::shell_sessions::Opened,
}

#[cfg(any(test, feature = "testkit"))]
impl PodShells {
    /// Adds a shell of `program` in `container` of `pod`, not connected yet.
    pub fn draw(&self, pod: &kd_api::ObjectKey, container: &str, program: &str) -> DrawnShell {
        let opened = self.0.add(
            "test",
            pod.clone(),
            container.to_string(),
            program.to_string(),
            None,
        );
        DrawnShell {
            id: opened.id,
            shells: self.clone(),
            opened,
        }
    }

    /// Adds a debug shell beside the container `debug` names, whose container is not in the Pod
    /// yet.
    pub fn draw_debug(
        &self,
        pod: &kd_api::ObjectKey,
        debug: kd_api::debug_shell::DebugShell,
    ) -> DrawnShell {
        let opened = self.0.add(
            "test",
            pod.clone(),
            "debugger-test1".to_string(),
            "sh".to_string(),
            Some(debug),
        );
        let shell = DrawnShell {
            id: opened.id,
            shells: self.clone(),
            opened,
        };
        shell.step(Some(kd_api::debug_shell::DebugStep::Adding));
        shell
    }
}

#[cfg(any(test, feature = "testkit"))]
impl DrawnShell {
    /// Its debug container is at `step`; `None`: it runs, and the app connects.
    pub fn step(&self, step: Option<kd_api::debug_shell::DebugStep>) {
        self.shells.0.starting(self.id, step);
    }

    /// The program runs, and wrote `bytes`.
    pub fn write(&self, bytes: impl AsRef<[u8]>) {
        self.shells.0.opened(self.id);
        self.shells.0.wrote(self.id, bytes.as_ref());
    }

    /// The shell ended.
    pub fn end(&self, end: kd_api::pod_shell::ShellEnd) {
        self.shells.0.ended(self.id, end);
    }

    /// What was typed since the last call.
    pub fn typed(&mut self) -> Vec<u8> {
        self.opened.typed()
    }
}
