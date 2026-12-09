//! The diagnostic report: "Copier un rapport de diagnostic".
//!
//! The report goes into a bug report, so it leaves the machine. It is built from what
//! the app can count or name itself, never from text of the cluster or of the
//! kubeconfig:
//!
//! - the app version, the OS and its version, the UI stack and the WebKit version,
//!   the locale and the keyboard layout, the cache schema version;
//! - the connection: its state, whether the identity is confirmed (never the user
//!   or its groups), the auth method and the exec plugin, TLS verification, the
//!   server version, the External Secrets API served and the release of its
//!   controller (from the labels of its Deployment);
//! - the number of objects per kind, the state of the watches reduced to a kind and a
//!   freshness, the access limits reduced to a kind and a code, the last
//!   [`crate::MAX_RECENT_ERRORS`] errors (time, code and kind);
//! - the last panic: its report file name and where in the code it happened.
//!
//! What it never holds: the canonical sensitive list of [`crate::logging`] (Secret
//! values, tokens, keys, certificates, plugin arguments, environment and stderr, the
//! login-shell dump, `last-applied-configuration`, the installation key), and no name
//! either: no context, namespace or object name, no user or group, no server URL, no
//! path of the user's folders, no CRD group. The context name and an exec plugin
//! that is not a well-known one appear as pseudonyms: an HMAC with the installation key
//! (`kd_core::identity::report_pseudonym`), the same in every report of this
//! installation, meaningless to anyone else. Versions and locale come from the
//! cluster or the system: they are kept only when they are short and made of version
//! characters, else replaced by `(unreadable)`.
//!
//! The text is plain English, like the panic report: it is meant for the people who
//! fix the app, whatever the language of the UI. The UI shows it before it is copied.
//!
//! The report is built by a private module (it names kd-core, which no public module
//! of kd-shell may); the hosts write it ([`crate::Host::diagnostic_report`]), and so do
//! the two entry points below for a window without a host.

use kd_api::UnixMillis;

use crate::contexts::ContextEntry;
use crate::host::HostStatus;

/// The version of this text format (first line after the title).
pub const REPORT_FORMAT: u32 = 1;

/// What the UI knows and the host does not: given to [`crate::Host::diagnostic_report`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReportEnv {
    /// The UI stack and its version (`Dioxus 0.7.10`).
    pub ui: String,
    /// The locale of the user (`fr_FR`), if the UI could read it.
    pub locale: Option<String>,
    /// The keyboard layout (`com.apple.keylayout.French`), if the UI could read it.
    pub keyboard: Option<String>,
    /// How many restarts after a crash led to this process (`--restart-count`).
    pub restarts: u32,
}

/// The report of data no host of this process holds (the fixtures of the UI): no
/// installation key (pseudonyms for this report only) and no panic report.
pub fn standalone_report(
    status: &HostStatus,
    contexts: &[ContextEntry],
    env: &ReportEnv,
    now: UnixMillis,
) -> String {
    crate::diagnostic_report::standalone(status, contexts, env, now)
}

/// The report of the window a live start opens offline (too many restarts after a
/// crash, no host runs): the installation key of `config` if it exists (never created
/// here) and the panic reports of its logs folder, at the time of the call.
pub fn offline_report(
    config: &crate::live::LiveConfig,
    status: &HostStatus,
    contexts: &[ContextEntry],
    env: &ReportEnv,
) -> String {
    crate::diagnostic_report::offline(config, status, contexts, env)
}
