//! The words of the newer versions of Kubetaro: their switch and their notice
//! (`docs/behaviour.md`, N1).

/// Keys of the newer versions, so that the UI never spells a key by hand.
pub mod keys {
    /// "Don't show {version} again": the cross of the notice.
    pub const DISMISS: &str = "new_version.dismiss";
    /// "Kubetaro {version} is out": the notice.
    pub const OUT: &str = "new_version.out";
    /// "See what's new": the button that opens the page of the release.
    pub const PAGE: &str = "new_version.page";
    /// "Tell me about new versions": the switch, in the "⋯" menu.
    pub const SWITCH: &str = "new_version.switch";
    /// "Asks GitHub for the latest one, once a day at most": the line under the switch.
    pub const SWITCH_HINT: &str = "new_version.switch_hint";
}

/// Every key of [`keys`].
pub const ALL_KEYS: &[&str] = &[
    keys::DISMISS,
    keys::OUT,
    keys::PAGE,
    keys::SWITCH,
    keys::SWITCH_HINT,
];
