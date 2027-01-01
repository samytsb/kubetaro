//! The strings of the panel of the shells: its tabs and buttons, how a shell ended, and the
//! questions that would close one that runs.
//!
//! The words of the confirmation popup (`confirm.exec_*`) and of a shell in the terminal of
//! the user (`exec.*`) are used again and are not here.

/// Keys of the panel, so that the UI never spells a key by hand.
pub mod keys {
    /// "Open shells": the accessible name of the panel.
    pub const PANEL: &str = "pod_shell.panel";
    /// "Terminal of {shell}": the accessible name of the terminal.
    pub const TERMINAL: &str = "pod_shell.terminal";
    /// "Close {shell}": the cross of a tab.
    pub const CLOSE: &str = "pod_shell.close";
    /// "Enlarge".
    pub const ENLARGE: &str = "pod_shell.enlarge";
    /// "Reduce".
    pub const REDUCE: &str = "pod_shell.reduce";
    /// "Fold".
    pub const FOLD: &str = "pod_shell.fold";
    /// "Unfold".
    pub const UNFOLD: &str = "pod_shell.unfold";
    /// "Type in the terminal": the keycap while the app has the keyboard, and the sheet.
    pub const ENTER: &str = "pod_shell.enter";
    /// "Leave the terminal": the keycap while the terminal has it, and the sheet.
    pub const LEAVE: &str = "pod_shell.leave";
    /// "Connecting to {container}…".
    pub const CONNECTING: &str = "pod_shell.connecting";
    /// "Back to the end": the terminal is scrolled up.
    pub const TO_END: &str = "pod_shell.to_end";

    /// "The shell is closed."
    pub const END_EXITED: &str = "pod_shell.end.exited";
    /// "The program ended with code {code}."
    pub const END_EXITED_CODE: &str = "pod_shell.end.exited_code";
    /// The program was killed: the container stopped, or had no memory left.
    pub const END_KILLED: &str = "pod_shell.end.killed";
    /// "The connection was lost."
    pub const END_LOST: &str = "pod_shell.end.lost";
    /// "This image has no {program}."
    pub const END_NO_PROGRAM: &str = "pod_shell.end.no_program";
    /// The cluster refuses it (403).
    pub const END_FORBIDDEN: &str = "pod_shell.end.forbidden";
    /// "{container} does not run now."
    pub const END_NOT_RUNNING: &str = "pod_shell.end.not_running";
    /// "The cluster does not answer."
    pub const END_UNREACHABLE: &str = "pod_shell.end.unreachable";
    /// "The cluster refused the shell."
    pub const END_REFUSED: &str = "pod_shell.end.refused";
    /// "The shell could not open."
    pub const END_FAILED: &str = "pod_shell.end.failed";
    /// "The cluster could not run the shell (HTTP {status})."
    pub const END_FAILED_STATUS: &str = "pod_shell.end.failed_status";
    /// "Open again…": asks for the same shell.
    pub const REOPEN: &str = "pod_shell.reopen";
    /// "Another way in…": the same popup, after a refusal the terminal of the user may not
    /// meet.
    pub const OTHER_WAY: &str = "pod_shell.other_way";

    /// "In my terminal": the second button of the popup.
    pub const IN_TERMINAL: &str = "pod_shell.in_terminal";
    /// Why the shell of the popup opens in the terminal: `kubectl debug`.
    pub const TERMINAL_DEBUG: &str = "pod_shell.terminal_only.debug";
    /// Why the shell of the popup opens in the terminal: the app is not connected.
    pub const TERMINAL_OFFLINE: &str = "pod_shell.terminal_only.offline";

    /// "{shell} still runs: it will close."
    pub const CLOSES_ONE: &str = "pod_shell.closes.one_shell";
    /// "{count} shells still run and will close: {shells}."
    pub const CLOSES_MANY: &str = "pod_shell.closes.many_shells";
    /// "and {count} more": after the names of that line.
    pub const MORE: &str = "pod_shell.closes.more";
    /// "Quit Kubetaro?".
    pub const QUIT_TITLE: &str = "pod_shell.quit.title";
    /// "Quit".
    pub const QUIT: &str = "pod_shell.quit.submit";
    /// "Stay".
    pub const STAY: &str = "pod_shell.quit.stay";
}

/// Every key of [`keys`].
pub const ALL_KEYS: &[&str] = &[
    keys::PANEL,
    keys::TERMINAL,
    keys::CLOSE,
    keys::ENLARGE,
    keys::REDUCE,
    keys::FOLD,
    keys::UNFOLD,
    keys::ENTER,
    keys::LEAVE,
    keys::CONNECTING,
    keys::TO_END,
    keys::END_EXITED,
    keys::END_EXITED_CODE,
    keys::END_KILLED,
    keys::END_LOST,
    keys::END_NO_PROGRAM,
    keys::END_FORBIDDEN,
    keys::END_NOT_RUNNING,
    keys::END_UNREACHABLE,
    keys::END_REFUSED,
    keys::END_FAILED,
    keys::END_FAILED_STATUS,
    keys::REOPEN,
    keys::OTHER_WAY,
    keys::IN_TERMINAL,
    keys::TERMINAL_DEBUG,
    keys::TERMINAL_OFFLINE,
    keys::CLOSES_ONE,
    keys::CLOSES_MANY,
    keys::MORE,
    keys::QUIT_TITLE,
    keys::QUIT,
    keys::STAY,
];
