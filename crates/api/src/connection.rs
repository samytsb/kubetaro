//! The connection to the active context, as the live host reports it to the UI.
//!
//! The live host sends a [`ConnectionEvent`] (inside [`crate::Event::Connection`])
//! each time something here changes, and keeps the whole picture in a
//! [`ConnectionStatus`] that the UI can read at any time. The UI answers with a
//! [`ConnectionCommand`] (inside [`crate::Command::Connection`]): approve or reject an
//! exec plugin, cancel a running plugin, retry after a failure, open the login command
//! of the failure in a terminal, add a folder to search for exec plugins.
//!
//! What never travels here: tokens, client keys and certificates, exec plugin arguments
//! and environment values, proxy URLs. Plugin stderr lines and the device code are shown
//! in the UI only: they are already sanitized by the core, and the `Debug` forms of this
//! module hide them, so that a log line never carries them.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::codes::{Code, Params};
use crate::key::Kind;

/// Everything the UI shows about the connection: the status bar, the banner, the badges
/// and the pending dialogs.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ConnectionStatus {
    /// The context in use, shown in the title bar at all times.
    /// `None` before a context is open (the picker at launch) and before a kubeconfig
    /// was read.
    pub context: Option<String>,
    /// Where the connection stands.
    pub state: ConnectionState,
    /// No watch reaches the cluster, though the session goes on: see
    /// [`ConnectionStatus::shown_state`].
    #[serde(default)]
    pub unreachable: bool,
    /// Whether the data shown is confirmed to belong to the current identity.
    pub identity: IdentityStatus,
    /// The exec plugin waiting for the user's approval, if any.
    pub approval: Option<PluginApprovalRequest>,
    /// Types read in fewer namespaces than asked, or not at all (RBAC, namespace cap).
    pub limits: Vec<AccessLimit>,
    /// The kubeconfig asks for `insecure-skip-tls-verify`: a permanent badge.
    pub tls_verification_disabled: bool,
    /// The `gitVersion` of the API server, once known (diagnostic report).
    pub server_version: Option<String>,
    /// The External Secrets API the cluster serves, once discovery answered (diagnostic
    /// report).
    pub eso_api: Option<EsoApiState>,
    /// The release of the ESO controller, once read (diagnostic report).
    pub eso_release: Option<EsoRelease>,
}

impl ConnectionStatus {
    /// Where the connection stands for the user, and for what an action checks: offline while
    /// no watch of a connected session reaches the cluster. The session goes on, and its
    /// watches come back by themselves.
    pub fn shown_state(&self) -> &ConnectionState {
        match &self.state {
            ConnectionState::Connected if self.unreachable => &ConnectionState::Offline,
            state => state,
        }
    }
}

/// The release of the ESO controller, from the labels of its Deployment
/// (`app.kubernetes.io/version`, else `helm.sh/chart`), read in metadata form.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "release", rename_all = "snake_case")]
pub enum EsoRelease {
    /// The versions found (`v0.16.2`), sorted, usually one; only texts shaped like a
    /// version are kept.
    Versions {
        /// The versions.
        versions: Vec<String>,
    },
    /// No Deployment labelled `app.kubernetes.io/name=external-secrets` with a version.
    NotFound,
    /// Deployments cannot be listed, cluster-wide nor in the `external-secrets`
    /// namespace (403).
    Forbidden,
    /// The request failed, or the answer was not in metadata form.
    Failed {
        /// Why.
        code: Code,
    },
}

/// The External Secrets API of the cluster, as discovery found it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "eso", rename_all = "snake_case")]
pub enum EsoApiState {
    /// `external-secrets.io` is served at this version, which the app reads (`v1`,
    /// `v1beta1`).
    Served {
        /// The version watched.
        version: String,
    },
    /// The group is not served: ESO is not installed.
    Absent,
    /// The group is served in no version the app reads.
    Unsupported {
        /// The preferred version of the server.
        version: String,
    },
    /// Discovery failed: `v1` is tried.
    Unknown,
}

impl fmt::Debug for ConnectionStatus {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ConnectionStatus")
            .field("context", &self.context)
            .field("state", &self.state)
            .field("unreachable", &self.unreachable)
            .field("identity", &self.identity)
            .field("approval", &self.approval)
            .field("limits", &self.limits)
            .field("tls_verification_disabled", &self.tls_verification_disabled)
            .field("server_version", &self.server_version)
            .field("eso_api", &self.eso_api)
            .field("eso_release", &self.eso_release)
            .finish()
    }
}

/// Where the connection to the context stands (status bar and banner).
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ConnectionState {
    /// No live connection: no context open yet, or the live host before it starts.
    #[default]
    Offline,
    /// The kubeconfig and the login-shell environment are being read; the cache is
    /// shown.
    Starting,
    /// The exec plugin waits for the user's approval ([`ConnectionStatus::approval`]).
    AwaitingApproval {
        /// The plugin name.
        plugin: String,
    },
    /// Credentials are being obtained: "Connexion à `<ctx>`…" with "Annuler"
    /// ([`ConnectionCommand::Cancel`]).
    Connecting {
        /// The exec plugin running, if credentials come from one.
        plugin: Option<String>,
        /// The last sanitized stderr lines of the plugin, shown live (UI only).
        stderr_tail: Vec<String>,
    },
    /// The plugin opened a browser or shows a device code: both are shown live, with
    /// "Annuler".
    Interactive {
        /// The plugin name.
        plugin: String,
        /// The URL the plugin printed, if any.
        url: Option<String>,
        /// The device code the plugin printed, if any.
        device_code: Option<String>,
        /// The last sanitized stderr lines of the plugin (UI only).
        stderr_tail: Vec<String>,
    },
    /// Connected: the watches run.
    Connected,
    /// The connection failed; the banner shows the failure with "Réessayer"
    /// ([`ConnectionCommand::Retry`]). The cache stays shown.
    Failed {
        /// What failed.
        failure: ConnectionFailure,
    },
}

impl fmt::Debug for ConnectionState {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConnectionState::Offline => formatter.write_str("Offline"),
            ConnectionState::Starting => formatter.write_str("Starting"),
            ConnectionState::AwaitingApproval { plugin } => formatter
                .debug_struct("AwaitingApproval")
                .field("plugin", plugin)
                .finish(),
            ConnectionState::Connecting {
                plugin,
                stderr_tail,
            } => formatter
                .debug_struct("Connecting")
                .field("plugin", plugin)
                .field("stderr_lines", &stderr_tail.len())
                .finish(),
            ConnectionState::Interactive {
                plugin,
                url,
                device_code,
                stderr_tail,
            } => formatter
                .debug_struct("Interactive")
                .field("plugin", plugin)
                .field("has_url", &url.is_some())
                .field("has_device_code", &device_code.is_some())
                .field("stderr_lines", &stderr_tail.len())
                .finish(),
            ConnectionState::Connected => formatter.write_str("Connected"),
            ConnectionState::Failed { failure } => formatter
                .debug_struct("Failed")
                .field("failure", failure)
                .finish(),
        }
    }
}

impl ConnectionState {
    /// Whether a plugin runs or waits, so that "Annuler" is offered.
    pub fn can_cancel(&self) -> bool {
        matches!(
            self,
            ConnectionState::Connecting {
                plugin: Some(_),
                ..
            } | ConnectionState::Interactive { .. }
                | ConnectionState::AwaitingApproval { .. }
        )
    }

    /// Whether "Réessayer" is offered.
    pub fn can_retry(&self) -> bool {
        matches!(self, ConnectionState::Failed { .. })
    }
}

/// A connection failure, rendered with the catalog: what failed, the cause, then the
/// action and the code.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionFailure {
    /// The code: `auth.plugin_timeout`, `auth.plugin_not_found`,
    /// `auth.credentials_expired`, `auth.plugin_needs_tty`, `auth.kubeconfig_*`,
    /// `auth.tls_failed`, `watch.unreachable`, ...
    pub code: Code,
    /// Its parameters (names only; `command` for the re-login command).
    pub params: Params,
    /// The command to run again in a terminal (`aws sso login --profile dev`,
    /// `gcloud auth login`, `az login`, or the plugin name), for expired credentials,
    /// a plugin that needs a TTY or that timed out. Copyable text; the app opens it in a
    /// terminal only on a click of "Lancer dans un terminal"
    /// ([`ConnectionFailure::login_in_terminal`]), never by itself.
    pub relogin_command: Option<String>,
    /// [`ConnectionFailure::relogin_command`] is the login command of a CLI the host
    /// knows (aws, gcloud, az; never the bare name of another plugin): the UI may offer
    /// "Lancer dans un terminal" ([`ConnectionCommand::RunLoginInTerminal`]). Absent
    /// from a JSON form: `false`.
    #[serde(default)]
    pub login_in_terminal: bool,
    /// The `installHint` of the kubeconfig exec section, sanitized, for a plugin that
    /// is not found.
    pub install_hint: Option<String>,
    /// The last sanitized stderr lines of the plugin run that failed (UI only, hidden
    /// from `Debug`); empty when no plugin ran for this failure or it printed nothing,
    /// never the lines of an earlier run.
    pub stderr_tail: Vec<String>,
}

impl ConnectionFailure {
    /// A failure with a code and parameters only.
    pub fn new(code: Code, params: Params) -> Self {
        ConnectionFailure {
            code,
            params,
            relogin_command: None,
            login_in_terminal: false,
            install_hint: None,
            stderr_tail: Vec::new(),
        }
    }
}

impl fmt::Debug for ConnectionFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ConnectionFailure")
            .field("code", &self.code)
            .field("params", &self.params)
            .field("has_relogin_command", &self.relogin_command.is_some())
            .field("login_in_terminal", &self.login_in_terminal)
            .field("has_install_hint", &self.install_hint.is_some())
            .field("stderr_lines", &self.stderr_tail.len())
            .finish()
    }
}

/// An exec plugin the user must approve before it runs: each plugin is approved once,
/// for its fingerprint; a plugin that is not approved never runs.
///
/// The dialog shows the plugin, its resolved program and the kubeconfig file. The
/// arguments and the environment of the plugin are part of the fingerprint but are
/// never shown or sent here (they may hold secrets).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginApprovalRequest {
    /// The context it connects to.
    pub context: String,
    /// The plugin name (`aws`, `gke-gcloud-auth-plugin`, `kubelogin`).
    pub plugin: String,
    /// The absolute path of the program that will run.
    pub program: String,
    /// The kubeconfig file that defines the user.
    pub kubeconfig_file: String,
    /// The approval fingerprint (64 hex characters): send it back in
    /// [`ConnectionCommand::ApprovePlugin`] or [`ConnectionCommand::RejectPlugin`].
    pub fingerprint: String,
}

/// Whether the data shown belongs to the confirmed identity.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "identity", rename_all = "snake_case")]
pub enum IdentityStatus {
    /// Not confirmed: the data carries "identité non confirmée".
    #[default]
    Unconfirmed,
    /// SelfSubjectReview is not served (Kubernetes before 1.28): the identity stays
    /// unconfirmed for this session.
    Unavailable,
    /// SelfSubjectReview confirmed the identity, and the cache shown is its own.
    Confirmed {
        /// The normalized user name (EKS: the canonical role ARN).
        user: String,
        /// The groups, sorted.
        groups: Vec<String>,
    },
    /// The identity is confirmed, but the cache opened at startup belonged to another
    /// identity (or another environment): it was hidden, never shown as this
    /// identity's data ("Ce cache appartient à une autre identité : masqué"). The data
    /// now shown is the confirmed identity's own.
    Different {
        /// The confirmed user name.
        user: String,
        /// The groups, sorted.
        groups: Vec<String>,
    },
}

impl IdentityStatus {
    /// The confirmed user name, if any.
    pub fn user(&self) -> Option<&str> {
        match self {
            IdentityStatus::Confirmed { user, .. } | IdentityStatus::Different { user, .. } => {
                Some(user)
            }
            IdentityStatus::Unconfirmed | IdentityStatus::Unavailable => None,
        }
    }

    /// Whether the identity is confirmed (exec and delete stay disabled otherwise).
    pub fn is_confirmed(&self) -> bool {
        self.user().is_some()
    }
}

/// A type read in fewer namespaces than asked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccessLimit {
    /// The kind.
    pub kind: Kind,
    /// Why, and what is watched instead.
    pub reason: AccessLimitReason,
}

/// Why a type is read in fewer namespaces.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum AccessLimitReason {
    /// The cluster-wide list or watch was refused: the type is watched namespace by
    /// namespace ("Vue limitée à N namespaces (droits)").
    Rights {
        /// The namespaces watched instead.
        namespaces: Vec<String>,
        /// The refusal: `rbac.forbidden` with verb, resource and user.
        code: Code,
        /// Its parameters.
        params: Params,
        /// The `kubectl auth can-i` command to copy ("à demander à un admin").
        can_i: Option<String>,
    },
    /// The type cannot be read at all: greyed, "non lisible : droits insuffisants".
    Unreadable {
        /// The refusal: `rbac.forbidden`.
        code: Code,
        /// Its parameters.
        params: Params,
        /// The `kubectl auth can-i` command to copy.
        can_i: Option<String>,
    },
    /// The namespace cap left namespaces out ("50 namespaces sur 83 (plafond)"),
    /// never shown as a lack of rights.
    NamespaceCap {
        /// The namespaces watched.
        tracked: u32,
        /// Every candidate namespace.
        total: u32,
        /// The namespaces left out ("non suivi").
        untracked: Vec<String>,
    },
}

/// What changed in the connection; the new [`ConnectionStatus`] is also in the host
/// status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "change", rename_all = "snake_case")]
pub enum ConnectionEvent {
    /// The connection state changed (connecting, device code, connected, failed).
    StateChanged {
        /// The new state.
        state: ConnectionState,
    },
    /// An exec plugin needs the user's approval: show the dialog, then answer with
    /// [`ConnectionCommand::ApprovePlugin`] or [`ConnectionCommand::RejectPlugin`].
    ApprovalRequested {
        /// What to approve.
        request: PluginApprovalRequest,
    },
    /// What [`ConnectionCommand::RunLoginInTerminal`] gave. Nothing comes when the host
    /// refused it (no failure with a known login command on screen).
    LoginInTerminal {
        /// A terminal opened, the command was copied, or the script failed.
        outcome: LoginTerminalOutcome,
    },
    /// The identity check finished (or the cache was found to belong to another
    /// identity).
    IdentityChecked {
        /// The new identity status.
        identity: IdentityStatus,
    },
    /// A type is read in fewer namespaces, or not at all.
    AccessLimited {
        /// The limit.
        limit: AccessLimit,
    },
}

/// What the UI answers to the connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum ConnectionCommand {
    /// Approve the exec plugin with this fingerprint (remembered for the next starts).
    ApprovePlugin {
        /// [`PluginApprovalRequest::fingerprint`].
        fingerprint: String,
    },
    /// Do not run the plugin: the app stays offline on the cache.
    RejectPlugin {
        /// [`PluginApprovalRequest::fingerprint`].
        fingerprint: String,
    },
    /// "Annuler": stop the running plugin (its whole process group).
    Cancel,
    /// "Réessayer": try again after a failure; the only way to run again a plugin that
    /// failed or went interactive.
    Retry,
    /// "Lancer dans un terminal": open the system terminal on the login command of the
    /// failure on screen ([`ConnectionFailure::login_in_terminal`]). The UI sends no
    /// command text: the host builds the command again from the context and the
    /// environment of the failure it holds, and does nothing (a debug log line) when
    /// the current state is not such a failure. The user then clicks "Réessayer": the
    /// host never retries by itself.
    RunLoginInTerminal {
        /// The language the UI shows, as a language code (`"en"`, `"fr"`, `"es"`,
        /// `"de"`, `"pt"`): the lines the login script prints are in this language.
        /// Empty or unknown (also absent from a JSON form): English. It changes nothing
        /// else.
        #[serde(default)]
        language: String,
    },
    /// "Ajouter un dossier…" (a plugin not found): search this folder for exec plugins
    /// (and kubectl) too, after the `PATH` of the login shell and the `extra_path` of
    /// the settings, so a program found earlier is never shadowed. The UI sends it once
    /// the folder is picked and remembered in `preferences.toml`. The host checks it
    /// again (an absolute path of an existing folder that a `PATH` can hold: no `:` and
    /// no line break; otherwise it does nothing, a debug log line) and adds it if it is
    /// new. While it waits after a failure, or while a running session shows that its
    /// plugin is not found, it then tries again at once, as "Réessayer" does; otherwise
    /// the folder is used from the next attempt. A plugin found there is a program never
    /// approved: the approval dialog shows before it runs.
    AddPluginFolder {
        /// The absolute path of the folder.
        path: String,
    },
}

/// What opening the login command in a terminal gave
/// ([`ConnectionEvent::LoginInTerminal`]): the same outcomes as an exec.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum LoginTerminalOutcome {
    /// A terminal opened on the login command: "Ouvert dans Terminal" next to the
    /// button.
    Launched {
        /// The terminal used (`Terminal`, `gnome-terminal`, the settings template).
        terminal: String,
    },
    /// No terminal could be opened: the command is on the clipboard (`copied`), or the
    /// UI must offer to copy it (`copied` false).
    Copied {
        /// The login command line (no secret: the CLI and the profile name).
        command: String,
        /// The host put it on the clipboard.
        copied: bool,
        /// Why (`exec.terminal_not_found`, `exec.launch_failed`).
        code: Code,
    },
    /// The script could not be written (`exec.script_failed`) or built
    /// (`exec.invalid_argument`).
    Failed {
        /// Why.
        code: Code,
        /// Its parameters.
        params: Params,
    },
}

impl fmt::Debug for LoginTerminalOutcome {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoginTerminalOutcome::Launched { terminal } => formatter
                .debug_struct("Launched")
                .field("terminal", terminal)
                .finish(),
            LoginTerminalOutcome::Copied { copied, code, .. } => formatter
                .debug_struct("Copied")
                .field("copied", copied)
                .field("code", code)
                .finish(),
            LoginTerminalOutcome::Failed { code, params } => formatter
                .debug_struct("Failed")
                .field("code", code)
                .field("params", params)
                .finish(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_round_trip_as_tagged_json() {
        let event = ConnectionEvent::StateChanged {
            state: ConnectionState::Interactive {
                plugin: "kubelogin".to_string(),
                url: Some("https://microsoft.com/devicelogin".to_string()),
                device_code: Some("ABCD-EFGH".to_string()),
                stderr_tail: vec!["To sign in, use a web browser".to_string()],
            },
        };
        let json = serde_json::to_string(&event).unwrap();
        assert!(json.starts_with(r#"{"change":"state_changed","state":{"state":"interactive""#));
        let back: ConnectionEvent = serde_json::from_str(&json).unwrap();
        assert_eq!(back, event);

        let command = ConnectionCommand::ApprovePlugin {
            fingerprint: "ab".repeat(32),
        };
        let json = serde_json::to_string(&command).unwrap();
        let back: ConnectionCommand = serde_json::from_str(&json).unwrap();
        assert_eq!(back, command);
    }

    /// "Lancer dans un terminal" carries no command text, only the language; a failure
    /// of an older JSON form does not offer it.
    #[test]
    fn the_login_in_a_terminal_carries_no_command_text() {
        let command = ConnectionCommand::RunLoginInTerminal {
            language: "fr".to_string(),
        };
        let json = serde_json::to_string(&command).unwrap();
        assert_eq!(
            json,
            r#"{"action":"run_login_in_terminal","language":"fr"}"#
        );
        let back: ConnectionCommand = serde_json::from_str(&json).unwrap();
        assert_eq!(back, command);
        let bare: ConnectionCommand =
            serde_json::from_str(r#"{"action":"run_login_in_terminal"}"#).unwrap();
        assert_eq!(
            bare,
            ConnectionCommand::RunLoginInTerminal {
                language: String::new()
            }
        );

        let failure = ConnectionFailure::new(Code::AuthCredentialsExpired, Params::new());
        assert!(!failure.login_in_terminal);
        let mut json = serde_json::to_value(&failure).unwrap();
        json.as_object_mut().unwrap().remove("login_in_terminal");
        let old: ConnectionFailure = serde_json::from_value(json).unwrap();
        assert!(!old.login_in_terminal);

        let event = ConnectionEvent::LoginInTerminal {
            outcome: LoginTerminalOutcome::Copied {
                command: "aws sso login --profile witness".to_string(),
                copied: true,
                code: Code::ExecTerminalNotFound,
            },
        };
        let json = serde_json::to_string(&event).unwrap();
        let back: ConnectionEvent = serde_json::from_str(&json).unwrap();
        assert_eq!(back, event);
        // The profile name stays out of log lines.
        assert!(!format!("{event:?}").contains("witness"), "{event:?}");
    }

    /// "Ajouter un dossier…" carries the folder picked, and nothing else.
    #[test]
    fn a_plugin_folder_travels_as_its_path() {
        let command = ConnectionCommand::AddPluginFolder {
            path: "/opt/tools/bin".to_string(),
        };
        let json = serde_json::to_string(&command).unwrap();
        assert_eq!(
            json,
            r#"{"action":"add_plugin_folder","path":"/opt/tools/bin"}"#
        );
        let back: ConnectionCommand = serde_json::from_str(&json).unwrap();
        assert_eq!(back, command);
        // The path is required: a command without one is not a command.
        assert!(
            serde_json::from_str::<ConnectionCommand>(r#"{"action":"add_plugin_folder"}"#).is_err()
        );
    }

    #[test]
    fn debug_hides_stderr_and_codes_shown_to_the_user_only() {
        let state = ConnectionState::Interactive {
            plugin: "aws".to_string(),
            url: Some("https://device.example/witness".to_string()),
            device_code: Some("WITNESS-CODE".to_string()),
            stderr_tail: vec!["witness line".to_string()],
        };
        let mut failure = ConnectionFailure::new(Code::AuthCredentialsExpired, Params::new());
        failure.stderr_tail = vec!["witness stderr".to_string()];
        failure.relogin_command = Some("aws sso login --profile witness".to_string());
        let status = ConnectionStatus {
            state: state.clone(),
            ..ConnectionStatus::default()
        };
        for debug in [
            format!("{state:?}"),
            format!("{failure:?}"),
            format!("{status:?}"),
        ] {
            assert!(!debug.to_lowercase().contains("witness"), "{debug}");
        }
    }

    #[test]
    fn cancel_and_retry_follow_the_state() {
        assert!(
            ConnectionState::AwaitingApproval {
                plugin: "aws".to_string()
            }
            .can_cancel()
        );
        assert!(!ConnectionState::Connected.can_cancel());
        let failed = ConnectionState::Failed {
            failure: ConnectionFailure::new(Code::AuthPluginTimeout, Params::new()),
        };
        assert!(failed.can_retry());
        assert!(!ConnectionState::Starting.can_retry());
        assert!(
            IdentityStatus::Different {
                user: "u".to_string(),
                groups: Vec::new()
            }
            .is_confirmed()
        );
        assert!(!IdentityStatus::Unavailable.is_confirmed());
    }
}
