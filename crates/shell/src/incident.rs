//! What the incident report hides (rules Y of `docs/behaviour.md`).
//!
//! The report is written by the UI, from texts of the cluster, and leaves the app by the hand
//! of the user. Every one of these texts goes through [`hide`] first: the same redaction as
//! what the assistant sends (tokens, passwords in a `key=value`, the account of a URL, keys on
//! several lines). It is no guarantee, and the dialog says so.

/// A text without what looks like a secret.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Hidden {
    /// The text, with `[REDACTED]` in place of each value.
    pub text: String,
    /// The values hidden in it.
    pub count: u32,
}

/// Hides what looks like a secret in `text`. A text of several lines keeps them.
pub fn hide(text: &str) -> Hidden {
    crate::incident_host::hide(text)
}
