//! The strings of a debug container: its popup, how it starts in the panel of the shells, and
//! why it cannot (rules T7 to T12 of `docs/behaviour.md`).
//!
//! The common words of a popup (`confirm.*`) and of a shell (`pod_shell.*`) are used again and
//! are not here.

/// Keys of the debug shells, so that the UI never spells a key by hand.
pub mod keys {
    /// "Debug container…": opens the popup, from the list of the containers and under a shell
    /// that found no program.
    pub const BESIDE: &str = "debug_shell.beside";

    /// "Add a debug container beside {container}": what the popup asks.
    pub const ADD: &str = "debug_shell.add.title";
    /// "Add and open": its button.
    pub const ADD_SUBMIT: &str = "debug_shell.add.submit";
    /// "Open a shell in the debug container {container}": the popup when one runs already.
    pub const ENTER: &str = "debug_shell.enter.title";
    /// "{container} runs already in this Pod: nothing is added."
    pub const ENTER_NOTE: &str = "debug_shell.enter.note";
    /// "Add another one".
    pub const ANOTHER: &str = "debug_shell.enter.another";
    /// "The Pod is being read…".
    pub const READING: &str = "debug_shell.reading";

    /// "Beside": the container aimed at.
    pub const ROW_TARGET: &str = "debug_shell.row.target";
    /// "Image".
    pub const ROW_IMAGE: &str = "debug_shell.row.image";
    /// "Rights".
    pub const ROW_RIGHTS: &str = "debug_shell.row.rights";
    /// What the field takes, when it holds something else.
    pub const NOT_AN_IMAGE: &str = "debug_shell.image.invalid";
    /// The usual rights.
    pub const RIGHTS: &str = "debug_shell.rights.usual";
    /// The restricted ones, with their {user}.
    pub const RIGHTS_RESTRICTED: &str = "debug_shell.rights.restricted";
    /// The Node downloads the image.
    pub const NOTE_IMAGE: &str = "debug_shell.note.image";
    /// Nothing keeps running, and the container stays listed.
    pub const NOTE_STAYS: &str = "debug_shell.note.stays";
    /// {container} does not run: its processes will not be seen.
    pub const NOTE_APART: &str = "debug_shell.note.apart";

    /// "Adding a debug container to {pod}…".
    pub const ADDING: &str = "debug_shell.step.adding";
    /// "The Node downloads {image} and starts it…".
    pub const STARTING: &str = "debug_shell.step.starting";

    /// "Change the image…".
    pub const CHANGE_IMAGE: &str = "debug_shell.change_image";
    /// "With restricted rights…".
    pub const RESTRICTED: &str = "debug_shell.restricted";

    /// The Node cannot download {image}.
    pub const END_IMAGE: &str = "debug_shell.end.image";
    /// {image} has no `sh` either.
    pub const END_NO_SHELL: &str = "debug_shell.end.no_shell";
    /// The account may not {verb} {resource} (403).
    pub const END_FORBIDDEN: &str = "debug_shell.end.forbidden";
    /// A security policy refuses it.
    pub const END_POLICY: &str = "debug_shell.end.policy";
    /// It refuses the restricted rights too.
    pub const END_POLICY_RESTRICTED: &str = "debug_shell.end.policy_restricted";
    /// Before Kubernetes 1.23.
    pub const END_TOO_OLD: &str = "debug_shell.end.too_old";
    /// The Pod is static.
    pub const END_STATIC_POD: &str = "debug_shell.end.static_pod";
    /// The Pod ended.
    pub const END_POD_ENDED: &str = "debug_shell.end.pod_ended";
    /// The Pod is gone.
    pub const END_POD_GONE: &str = "debug_shell.end.pod_gone";
    /// The Node cannot start the container.
    pub const END_CANNOT_START: &str = "debug_shell.end.cannot_start";
    /// It ended at once with {code}.
    pub const END_STOPPED: &str = "debug_shell.end.stopped";
    /// It did not start within {minutes} minutes.
    pub const END_TIMEOUT: &str = "debug_shell.end.timeout";
    /// The request had no answer.
    pub const END_NO_ANSWER: &str = "debug_shell.end.no_answer";
    /// The cluster refused it.
    pub const END_REFUSED: &str = "debug_shell.end.refused";
    /// "The debug container could not open."
    pub const END_FAILED: &str = "debug_shell.end.failed";
    /// "The cluster could not open the debug container (HTTP {status})."
    pub const END_FAILED_STATUS: &str = "debug_shell.end.failed_status";
    /// The connection was lost once the shell ran: the container ends by itself.
    pub const END_LOST: &str = "debug_shell.end.lost";
}

/// Every key of [`keys`].
pub const ALL_KEYS: &[&str] = &[
    keys::BESIDE,
    keys::ADD,
    keys::ADD_SUBMIT,
    keys::ENTER,
    keys::ENTER_NOTE,
    keys::ANOTHER,
    keys::READING,
    keys::ROW_TARGET,
    keys::ROW_IMAGE,
    keys::ROW_RIGHTS,
    keys::NOT_AN_IMAGE,
    keys::RIGHTS,
    keys::RIGHTS_RESTRICTED,
    keys::NOTE_IMAGE,
    keys::NOTE_STAYS,
    keys::NOTE_APART,
    keys::ADDING,
    keys::STARTING,
    keys::CHANGE_IMAGE,
    keys::RESTRICTED,
    keys::END_IMAGE,
    keys::END_NO_SHELL,
    keys::END_FORBIDDEN,
    keys::END_POLICY,
    keys::END_POLICY_RESTRICTED,
    keys::END_TOO_OLD,
    keys::END_STATIC_POD,
    keys::END_POD_ENDED,
    keys::END_POD_GONE,
    keys::END_CANNOT_START,
    keys::END_STOPPED,
    keys::END_TIMEOUT,
    keys::END_NO_ANSWER,
    keys::END_REFUSED,
    keys::END_FAILED,
    keys::END_FAILED_STATUS,
    keys::END_LOST,
];
