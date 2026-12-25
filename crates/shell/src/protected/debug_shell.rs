//! The debug container of a Pod, on the engine thread: what its popup waits for, and what its
//! buttons send (T8).

use kd_api::ObjectKey;
use kd_api::debug_shell::{DebugChoice, DebugFacts, DebugPod, DebugRead, is_image_name};
use kd_api::protected::{ConfirmationRequest, ExecShellChoice, ProtectedAction};

use super::{ProtectedHost, ProtectedTask};

/// A confirmed debug shell, for the I/O side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DebugTask {
    /// The Pod.
    pub(crate) pod: ObjectKey,
    /// The container it is beside.
    pub(crate) target: String,
    /// The Pod as the popup showed it.
    pub(crate) facts: DebugPod,
    /// The container has the restricted rights.
    pub(crate) restricted: bool,
    /// The button pressed.
    pub(crate) choice: DebugChoice,
}

/// What the popup of `shell` says of the debug container the app adds, before its Pod is read.
pub(super) fn facts(shell: ExecShellChoice) -> DebugFacts {
    DebugFacts {
        restricted: shell == ExecShellChoice::DebugRestricted,
        pod: DebugRead::Waiting,
    }
}

/// Whether `choice` is a button `pending` has: its Pod was read, and can take a container or
/// runs the one to enter.
pub(super) fn offers(pending: &ConfirmationRequest, choice: &DebugChoice) -> bool {
    let debug = pending.exec.as_ref().and_then(|exec| exec.debug.as_ref());
    let Some(pod) = debug.and_then(DebugFacts::ready) else {
        return false;
    };
    match choice {
        DebugChoice::Add { .. } => true,
        DebugChoice::Enter { container } => pod.running.iter().any(|c| c.name == *container),
    }
}

/// Whether what the user typed can be sent. The field of the popup says so before.
pub(super) fn is_valid(choice: &DebugChoice) -> bool {
    match choice {
        DebugChoice::Add { image } => is_image_name(image),
        DebugChoice::Enter { .. } => true,
    }
}

/// What the button `choice` of `pending` sends.
pub(super) fn task(pending: &ConfirmationRequest, choice: &DebugChoice) -> Option<DebugTask> {
    let ProtectedAction::Exec { pod, container, .. } = &pending.action else {
        return None;
    };
    let debug = pending.exec.as_ref()?.debug.as_ref()?;
    Some(DebugTask {
        pod: pod.clone(),
        target: container.clone(),
        facts: debug.ready()?.clone(),
        restricted: debug.restricted,
        choice: choice.clone(),
    })
}

impl ProtectedHost {
    /// The read the popup of a debug container just opened waits for.
    pub(super) fn read_debug(&mut self) -> Vec<ProtectedTask> {
        let Some(pending) = &self.pending else {
            return Vec::new();
        };
        let ProtectedAction::Exec { pod, container, .. } = &pending.action else {
            return Vec::new();
        };
        if pending
            .exec
            .as_ref()
            .is_none_or(|exec| exec.debug.is_none())
        {
            return Vec::new();
        }
        let (pod, container) = (pod.clone(), container.clone());
        let id = self.next_id();
        self.reading_facts = Some(id);
        vec![ProtectedTask::ReadDebug { id, pod, container }]
    }

    /// The Pod was read: the popup comes again and says it, or why it cannot take a container.
    pub(super) fn debug_read(&mut self, id: u64, read: DebugRead) {
        if self.reading_facts != Some(id) {
            // The popup was closed or replaced.
            return;
        }
        self.reading_facts = None;
        let Some(mut pending) = self.pending.take() else {
            return;
        };
        if let Some(debug) = pending.exec.as_mut().and_then(|exec| exec.debug.as_mut()) {
            debug.pod = read;
        }
        self.show(pending);
    }
}
