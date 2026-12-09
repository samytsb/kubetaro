//! Which context the app opens at launch: the launch rule.
//!
//! 1. `--context NAME` given: open it, as before (a name the kubeconfig does not hold
//!    shows its failure, `auth.context_not_found`, like any failed connection). A
//!    blank name is no name (the command line refuses it).
//! 2. First launch: no context was ever opened in this app (the preferences hold no
//!    [`Preferences::last_context`](crate::settings::Preferences::last_context)): the
//!    picker, and **nothing connects** until a pick ([`crate::live::NoContextHost`]).
//! 3. Otherwise the kubeconfig's `current-context`, when the kubeconfig lists it and
//!    its auth is supported: open it, as the app always did.
//! 4. Otherwise (no `current-context`, one the kubeconfig does not list, an auth the
//!    app does not support, no usable kubeconfig): the picker, nothing connects. A
//!    `current-context` listed without the cluster or user entry it names is not in
//!    the kubeconfig either (opened, it would fail at once with
//!    `auth.context_not_found`).
//!
//! The author chose this on 2026-11-17 and again on 2026-11-24: the app follows the
//! kubeconfig's `current-context` (switched with `kubectl config use-context` or the
//! picker), it never reopens the context opened last in the app by itself. The
//! picker marks the `current-context` ([`ContextEntry::kubeconfig_current`]) and
//! highlights it first.
//!
//! A pick starts exactly the host a launch with `--context NAME` starts ([`pick`]).
//! Every live host records the context it opens as the last one once its threads run,
//! before its start returns ([`PreferencesWriter::set_last_context`], through
//! [`LiveConfig::preferences`]), when its auth is supported: from then on the first
//! launch is over. A relaunch after a core panic reopens the same context (the
//! relaunch repeats it as `--context`, with every kubeconfig file opened in the app).
//!
//! The kubeconfig files opened in the app ("Open a kubeconfig file…", remembered in
//! the preferences) never change which context opens: the rule reads the launch sources
//! only (the `--kubeconfig` flags, else `KUBECONFIG`, else the default file, and the
//! `extra_kubeconfigs` of the settings). A `current-context` that only an opened file
//! defines is not listed for the rule ([`PickReason::CurrentGone`]), one whose user entry
//! only an opened file holds has an unknown auth ([`PickReason::CurrentUnsupported`]),
//! and an opened file never sets the `current-context` (kd-core never takes it). Once a
//! context opens, every file is read, opened ones included.
//!
//! The rule decides from local data only: the flag, the preferences and the kubeconfig
//! files, read without any network access.
//!
//! ```no_run
//! # fn main() {
//! # let cli = kd_shell::cli::CliArgs::default();
//! use kd_shell::launch::{self, LaunchDecision};
//! use kd_shell::settings::PreferencesWriter;
//!
//! let Some((mut config, _settings_error, _migration)) =
//!     kd_shell::LiveConfig::from_process(&cli)
//! else {
//!     return;
//! };
//! // One writer per file: the UI keeps a clone for the language.
//! config.preferences = Some(PreferencesWriter::new(config.dirs.preferences_file()));
//! let (choice, decision) = launch::plan(config);
//! if let LaunchDecision::Pick { .. } = decision {
//!     // Show the picker: `choice` is `HostChoice::NoContext`, which runs nothing.
//! }
//! let host = kd_shell::Host::start(choice);
//! # let _ = host;
//! # }
//! ```
//!
//! [`ContextEntry::kubeconfig_current`]: crate::contexts::ContextEntry::kubeconfig_current
//! [`PreferencesWriter::set_last_context`]: crate::settings::PreferencesWriter::set_last_context
//! [`LiveConfig::preferences`]: crate::live::LiveConfig::preferences

use crate::live::{ContextList, HostChoice, LiveConfig};

/// What the launch rule decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchDecision {
    /// Open this context at once, as a launch with `--context` does.
    Open {
        /// The context name.
        context: String,
        /// Why this one.
        reason: OpenReason,
    },
    /// Show the picker; nothing connects until a pick.
    Pick {
        /// Why no context is opened.
        reason: PickReason,
    },
}

impl LaunchDecision {
    /// The context to open, if any.
    pub fn context(&self) -> Option<&str> {
        match self {
            LaunchDecision::Open { context, .. } => Some(context),
            LaunchDecision::Pick { .. } => None,
        }
    }
}

/// Why the launch opens a context.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OpenReason {
    /// The `--context` flag.
    Flag,
    /// The kubeconfig's `current-context`, listed and supported (not the first launch).
    CurrentContext,
}

/// Why the launch shows the picker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PickReason {
    /// No context was ever opened in this app.
    FirstLaunch,
    /// The kubeconfig names no `current-context` (or cannot be read:
    /// [`ContextList::error`] says why).
    NoCurrentContext,
    /// The `current-context` names a context the kubeconfig does not list, or lists
    /// without the cluster entry it names ([`plan`]).
    CurrentGone,
    /// The `current-context` uses an auth the app does not support (or names a user
    /// entry the kubeconfig does not hold: its auth is unknown).
    CurrentUnsupported,
}

/// The launch rule (see the module documentation): `flag` is the `--context` flag,
/// `opened_before` whether a context was ever opened in this app, `contexts` the
/// contexts of the kubeconfig files with their `current-context` (read without any
/// network access; not looked at when the flag is given or on the first launch). A
/// blank flag or `current-context` is none.
pub fn decide(flag: Option<&str>, opened_before: bool, contexts: &ContextList) -> LaunchDecision {
    if let Some(flag) = flag.filter(|name| !is_blank(name)) {
        return LaunchDecision::Open {
            context: flag.to_string(),
            reason: OpenReason::Flag,
        };
    }
    if !opened_before {
        return LaunchDecision::Pick {
            reason: PickReason::FirstLaunch,
        };
    }
    let Some(current) = contexts.current.as_deref().filter(|name| !is_blank(name)) else {
        return LaunchDecision::Pick {
            reason: PickReason::NoCurrentContext,
        };
    };
    // The first entry of a name wins, as in the merged kubeconfig.
    match contexts.contexts.iter().find(|entry| entry.name == current) {
        None => LaunchDecision::Pick {
            reason: PickReason::CurrentGone,
        },
        Some(entry) if !entry.auth.is_supported() => LaunchDecision::Pick {
            reason: PickReason::CurrentUnsupported,
        },
        Some(entry) => LaunchDecision::Open {
            context: entry.name.clone(),
            reason: OpenReason::CurrentContext,
        },
    }
}

/// Applies the launch rule to the configuration `main` built
/// ([`LiveConfig::from_process`]): its `context` is the `--context` flag, its
/// `preferences` say whether a context was ever opened in this app. Returns the host
/// to start, with the decision:
///
/// - [`LaunchDecision::Open`]: [`HostChoice::Live`] on that context (the configuration
///   of [`pick`]);
/// - [`LaunchDecision::Pick`]: [`HostChoice::NoContext`], which reads the context list
///   and runs nothing else.
///
/// Without preferences (no file path) it is a first launch. Reads the launch sources
/// (local only, never the files opened in the app) when there is no flag and a context
/// was opened before; a
/// `current-context` listed without the cluster entry it names gives
/// [`PickReason::CurrentGone`] (its user entry missing, [`decide`] already gives
/// [`PickReason::CurrentUnsupported`]).
pub fn plan(config: LiveConfig) -> (HostChoice, LaunchDecision) {
    let flag = config.context.clone().filter(|name| !is_blank(name));
    let opened_before = config.preferences.as_ref().is_some_and(|preferences| {
        preferences
            .current()
            .last_context
            .is_some_and(|name| !is_blank(&name))
    });
    let decision = if flag.is_none() && opened_before {
        let (contexts, current_whole) = crate::live_runtime::read_launch_contexts(&config);
        match decide(None, true, &contexts) {
            LaunchDecision::Open {
                reason: OpenReason::CurrentContext,
                ..
            } if !current_whole => LaunchDecision::Pick {
                reason: PickReason::CurrentGone,
            },
            decision => decision,
        }
    } else {
        decide(flag.as_deref(), opened_before, &ContextList::default())
    };
    let choice = match decision.context() {
        Some(context) => pick(&config, context),
        None => HostChoice::NoContext(Box::new(LiveConfig {
            context: None,
            ..config
        })),
    };
    (choice, decision)
}

/// Whether a context name is empty or only spaces (as a flag, the kubeconfig would
/// resolve it to its `current-context`).
fn is_blank(name: &str) -> bool {
    name.trim().is_empty()
}

/// The host a pick of `context` starts from `config` (the configuration of the
/// running live host or of the no-context start): `config` with `context` set, which
/// is exactly what a launch with `--context <context>` starts. A switch from an open
/// context keeps the rule of [`crate::live`]: the new host starts, then the old one
/// stops and kills its plugin (the UI drops it).
pub fn pick(config: &LiveConfig, context: &str) -> HostChoice {
    let mut config = config.clone();
    config.context = Some(context.to_string());
    HostChoice::Live(Box::new(config))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contexts::{AuthKind, ContextEntry};
    use crate::environment::Env;

    fn entry(name: &str, auth: AuthKind, kubeconfig_current: bool) -> ContextEntry {
        ContextEntry {
            name: name.to_string(),
            server: "k8s.test:6443".to_string(),
            auth,
            namespace: None,
            cached_at: None,
            current: false,
            kubeconfig_current,
            env: Env::Unknown,
            env_guessed: true,
            short_name: name.to_string(),
        }
    }

    fn list() -> ContextList {
        ContextList {
            files: Vec::new(),
            current: Some("prod-eu-west".to_string()),
            contexts: vec![
                entry("prod-eu-west", AuthKind::Token, true),
                entry("staging-eu", AuthKind::ClientCertificate, false),
                entry("legacy-oidc", AuthKind::Oidc, false),
                entry(
                    "old-gcp",
                    AuthKind::Unsupported {
                        name: "gcp".to_string(),
                    },
                    false,
                ),
            ],
            error: None,
            added: Vec::new(),
        }
    }

    fn open(context: &str, reason: OpenReason) -> LaunchDecision {
        LaunchDecision::Open {
            context: context.to_string(),
            reason,
        }
    }

    fn pick_for(reason: PickReason) -> LaunchDecision {
        LaunchDecision::Pick { reason }
    }

    #[test]
    fn the_flag_wins_over_everything() {
        let list = list();
        for opened_before in [false, true] {
            assert_eq!(
                decide(Some("staging-eu"), opened_before, &list),
                open("staging-eu", OpenReason::Flag)
            );
        }
        // As before: a name the kubeconfig does not hold is opened, and fails there.
        assert_eq!(
            decide(Some("typo"), true, &list),
            open("typo", OpenReason::Flag)
        );
        assert_eq!(
            decide(Some("legacy-oidc"), false, &ContextList::default()),
            open("legacy-oidc", OpenReason::Flag)
        );
        // An empty or blank flag is no flag.
        assert_eq!(
            decide(Some(""), false, &list),
            pick_for(PickReason::FirstLaunch)
        );
        assert_eq!(
            decide(Some(" "), false, &list),
            pick_for(PickReason::FirstLaunch)
        );
        assert_eq!(
            decide(Some(" \t\n"), true, &list),
            open("prod-eu-west", OpenReason::CurrentContext)
        );
    }

    #[test]
    fn the_first_launch_shows_the_picker_even_with_a_current_context() {
        let list = list();
        assert!(list.contexts.iter().any(|entry| entry.kubeconfig_current));
        assert_eq!(
            decide(None, false, &list),
            pick_for(PickReason::FirstLaunch)
        );
        assert_eq!(decide(None, false, &list).context(), None);
    }

    #[test]
    fn after_the_first_launch_the_current_context_opens_when_listed_and_supported() {
        let mut list = list();
        assert_eq!(
            decide(None, true, &list),
            open("prod-eu-west", OpenReason::CurrentContext)
        );
        list.current = Some("staging-eu".to_string());
        assert_eq!(
            decide(None, true, &list),
            open("staging-eu", OpenReason::CurrentContext)
        );
        list.current = Some("deleted-context".to_string());
        assert_eq!(decide(None, true, &list), pick_for(PickReason::CurrentGone));
        list.current = Some("legacy-oidc".to_string());
        assert_eq!(
            decide(None, true, &list),
            pick_for(PickReason::CurrentUnsupported)
        );
        list.current = Some("old-gcp".to_string());
        assert_eq!(
            decide(None, true, &list),
            pick_for(PickReason::CurrentUnsupported)
        );
        for none in [None, Some(String::new()), Some(" ".to_string())] {
            list.current = none;
            assert_eq!(
                decide(None, true, &list),
                pick_for(PickReason::NoCurrentContext)
            );
        }
        // The kubeconfig cannot be read: nothing to open.
        let broken = ContextList {
            error: Some((kd_api::Code::AuthKubeconfigInvalid, kd_api::Params::new())),
            ..ContextList::default()
        };
        assert_eq!(
            decide(None, true, &broken),
            pick_for(PickReason::NoCurrentContext)
        );
    }

    #[test]
    fn a_name_listed_twice_opens_its_first_entry() {
        let mut list = list();
        list.current = Some("dup".to_string());
        list.contexts.insert(0, entry("dup", AuthKind::Token, true));
        list.contexts.push(entry("dup", AuthKind::Oidc, false));
        assert_eq!(
            decide(None, true, &list),
            open("dup", OpenReason::CurrentContext)
        );
        list.contexts.remove(0);
        assert_eq!(
            decide(None, true, &list),
            pick_for(PickReason::CurrentUnsupported)
        );
    }
}
