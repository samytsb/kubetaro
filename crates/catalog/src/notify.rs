//! The words of the notifications of the new problems, and of their switch
//! (`docs/behaviour.md`, I8). What a notification says of one issue is the title of the
//! Issues screen ([`crate::issues`]).

/// Keys of the notifications, so that the UI never spells a key by hand.
pub mod keys {
    /// "{count} new issues" (counted): the title of a notification of several.
    pub const SEVERAL: &str = "notify.several";
    /// "Notify me of new issues": the switch, in the "⋯" menu.
    pub const SWITCH: &str = "notify.switch";
    /// "New issues will show here while Kubetaro is in the background.": the notification
    /// sent when the switch is turned on.
    pub const TURNED_ON: &str = "notify.turned_on";
}

/// Every key of [`keys`] (counted keys without their suffix).
pub const ALL_KEYS: &[&str] = &[keys::SEVERAL, keys::SWITCH, keys::TURNED_ON];
