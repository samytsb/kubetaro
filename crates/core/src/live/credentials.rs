//! Credentials and the [`CredentialSource`] trait: the boundary between the `auth`
//! module (which obtains credentials) and the `transport` module (which uses them).
//!
//! The app has its own credential provider (a tower auth layer in the transport, and a
//! rebuilt TLS connector for client certificates), because the exec path of kube-rs
//! neither streams stderr nor can be cancelled.

use std::fmt;
use std::path::PathBuf;

use kd_api::codes::param;
use kd_api::time::DurationMillis;
use kd_api::{Code, Params, UnixMillis};
use secrecy::SecretString;
use thiserror::Error;
use tokio::sync::watch;

use super::{BoxFuture, HasCode, params_of};

/// Margin before `expires_at` at which credentials are refreshed.
pub const EXPIRY_MARGIN_MS: DurationMillis = 60_000;

/// Credentials for the API server. Any combination is valid: a client certificate goes
/// in the TLS handshake, a bearer token in the `Authorization` header, none means
/// anonymous.
#[derive(Debug, Clone)]
pub struct Credentials {
    /// Bearer token for `Authorization: Bearer <token>`.
    pub bearer: Option<SecretString>,
    /// Client certificate and key for mutual TLS.
    pub client_identity: Option<ClientIdentity>,
    /// When the credentials expire (`status.expirationTimestamp` of an exec plugin);
    /// `None` when they do not expire (static token, certificate from a file).
    pub expires_at: Option<UnixMillis>,
    /// Increases each time the source obtains new credentials. The transport rebuilds
    /// its TLS connector (and the watches resume) only when the serial changes and a
    /// client identity is present.
    pub serial: u64,
}

impl Credentials {
    /// No credentials (anonymous requests).
    pub fn anonymous() -> Self {
        Credentials {
            bearer: None,
            client_identity: None,
            expires_at: None,
            serial: 0,
        }
    }

    /// A bearer token without expiry.
    pub fn bearer(token: impl Into<String>) -> Self {
        Credentials {
            bearer: Some(SecretString::from(token.into())),
            ..Credentials::anonymous()
        }
    }

    /// Whether the credentials must be refreshed at `now`: expired, or expiring within
    /// [`EXPIRY_MARGIN_MS`].
    pub fn needs_refresh_at(&self, now: UnixMillis) -> bool {
        self.expires_at
            .is_some_and(|expires_at| now + EXPIRY_MARGIN_MS >= expires_at)
    }
}

/// A client certificate chain and its private key, both PEM.
#[derive(Debug, Clone)]
pub struct ClientIdentity {
    /// The certificate chain (sensitive).
    pub certificate_pem: SecretString,
    /// The private key.
    pub key_pem: SecretString,
}

/// Why credentials are refreshed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RefreshReason {
    /// The API server answered 401 with the current credentials (the transport refreshes
    /// once, then gives up with [`AuthError::Unauthorized`]).
    Unauthorized,
    /// The credentials are about to expire.
    Expiring,
    /// The user pressed "Réessayer": clears a previous failure. Only this reason may run
    /// again a plugin that failed or opened a browser.
    UserRetry,
}

/// Obtains and caches the credentials of one context.
///
/// Implemented by the `auth` module (static token, token file, client certificate, exec
/// plugin) and by [`StaticCredentialSource`]. Used by the `transport` module through
/// `Arc<dyn CredentialSource>`.
///
/// Rules for implementations:
/// - one refresh at a time per context: concurrent callers wait for the same result;
/// - after a failure, [`CredentialSource::current`] and non-user refreshes return the
///   same error without running anything again, until a [`RefreshReason::UserRetry`];
/// - a failure is published as [`AuthProgress::Failed`], with the stderr tail of the run
///   that failed, before any caller gets the error: a caller that reads
///   [`CredentialSource::progress`] once the error came back finds that failure;
/// - an exec plugin that was not approved never runs ([`AuthError::PluginNotApproved`]).
pub trait CredentialSource: Send + Sync + 'static {
    /// Valid credentials: the cached ones while they are still usable, new ones
    /// otherwise. Each source sets when that is: the exec plugin source refreshes
    /// [`EXPIRY_MARGIN_MS`] before `expires_at`, but not before half of their lifetime.
    fn current(&self) -> BoxFuture<'_, Result<Credentials, AuthError>>;

    /// Drops the cached credentials and obtains new ones.
    fn refresh(&self, reason: RefreshReason) -> BoxFuture<'_, Result<Credentials, AuthError>>;

    /// Cancels a running exec plugin (kills its whole process group); the pending calls
    /// return [`AuthError::PluginCancelled`]. Does nothing when nothing runs. Called on
    /// "Annuler" and on a context switch.
    fn cancel(&self);

    /// What the source is doing, for the status bar and the device-code panel.
    fn progress(&self) -> watch::Receiver<AuthProgress>;
}

/// What a credential source is doing, for the UI ("Connexion à &lt;ctx&gt;…", device
/// code, plugin needs a TTY, expired credentials).
///
/// `stderr_tail` holds the last lines of the plugin stderr, sanitized (token-like words
/// redacted, the device code kept), at most
/// [`STDERR_TAIL_LINES`](crate::auth::STDERR_TAIL_LINES). It is for the UI only: never
/// log it. The `Debug` form shows only the number of lines and whether a URL or a code
/// is present.
///
/// A watch channel keeps only the latest value, so a reader can miss `Connecting` and
/// `Interactive` (a plugin that prints and exits at once): `Failed` carries the stderr
/// tail of the run that failed itself, and no reader needs an earlier state for it.
#[derive(Clone, PartialEq, Eq, Default)]
pub enum AuthProgress {
    /// Nothing runs.
    #[default]
    Idle,
    /// Credentials are being obtained (an exec plugin runs, a file is read).
    Connecting {
        /// The plugin name, for an exec plugin.
        plugin: Option<String>,
        /// When it started.
        started_at: UnixMillis,
        /// Last sanitized stderr lines.
        stderr_tail: Vec<String>,
    },
    /// The plugin opened a browser or printed a device code: the timeout is now 5 minutes
    /// and the UI shows the URL and the code with "Annuler".
    Interactive {
        /// The plugin name.
        plugin: String,
        /// The verification URL seen on stderr.
        url: Option<String>,
        /// The device code seen on stderr.
        device_code: Option<String>,
        /// Last sanitized stderr lines.
        stderr_tail: Vec<String>,
    },
    /// The last attempt failed; the UI shows the banner of this code with "Réessayer".
    Failed {
        /// The failure code.
        code: Code,
        /// Its parameters (names only).
        params: Params,
        /// The last sanitized stderr lines of the run that failed, the same lines as its
        /// last `Connecting` or `Interactive`. Empty when no plugin ran for this failure
        /// (not approved, not found, needs a terminal, a latched 401, a credentials
        /// file) or when the run printed nothing: a failure never shows the stderr of an
        /// earlier run.
        stderr_tail: Vec<String>,
    },
}

impl fmt::Debug for AuthProgress {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AuthProgress::Idle => formatter.write_str("Idle"),
            AuthProgress::Connecting {
                plugin,
                started_at,
                stderr_tail,
            } => formatter
                .debug_struct("Connecting")
                .field("plugin", plugin)
                .field("started_at", started_at)
                .field("stderr_lines", &stderr_tail.len())
                .finish(),
            AuthProgress::Interactive {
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
            AuthProgress::Failed {
                code,
                params,
                stderr_tail,
            } => formatter
                .debug_struct("Failed")
                .field("code", code)
                .field("params", params)
                .field("stderr_lines", &stderr_tail.len())
                .finish(),
        }
    }
}

/// Why credentials could not be obtained.
///
/// Messages are English, for logs; they name the plugin, a path or a context, never a
/// token, an argument, an environment value or plugin stderr.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum AuthError {
    /// The plugin binary is not on the resolved PATH (`auth.plugin_not_found`).
    #[error("exec plugin {plugin} not found on the resolved PATH")]
    PluginNotFound {
        /// Plugin name.
        plugin: String,
        /// How the PATH was read, for example `zsh -il`, when known.
        path_source: Option<String>,
    },
    /// The plugin did not answer in time (`auth.plugin_timeout`).
    #[error("exec plugin {plugin} did not answer in {seconds} s")]
    PluginTimeout {
        /// Plugin name.
        plugin: String,
        /// The timeout that expired (30 s, or 300 s once interactive).
        seconds: u64,
    },
    /// The plugin exited with an error (`auth.plugin_failed`).
    #[error("exec plugin {plugin} failed (exit code {exit_code:?})")]
    PluginFailed {
        /// Plugin name.
        plugin: String,
        /// Exit code, `None` when killed by a signal.
        exit_code: Option<i32>,
    },
    /// The plugin needs a TTY (`interactiveMode: Always`) (`auth.plugin_needs_tty`).
    #[error("exec plugin {plugin} needs a terminal")]
    PluginNeedsTty {
        /// Plugin name.
        plugin: String,
    },
    /// The plugin output is not a valid `ExecCredential` (`auth.plugin_invalid_output`).
    #[error("exec plugin {plugin} returned an invalid ExecCredential")]
    PluginInvalidOutput {
        /// Plugin name.
        plugin: String,
    },
    /// The user cancelled the plugin (`auth.plugin_cancelled`).
    #[error("exec plugin {plugin} was cancelled")]
    PluginCancelled {
        /// Plugin name.
        plugin: String,
    },
    /// The plugin is not approved, or its fingerprint changed (`auth.plugin_not_approved`).
    #[error("exec plugin {plugin} is not approved")]
    PluginNotApproved {
        /// Plugin name.
        plugin: String,
    },
    /// The plugin returned credentials that are already expired, or a token file or
    /// certificate expired (`auth.credentials_expired`).
    #[error("credentials expired")]
    CredentialsExpired {
        /// Plugin name, when the credentials came from a plugin (the catalog then gives
        /// the command to run again).
        plugin: Option<String>,
    },
    /// A token file, client certificate or key file cannot be read or parsed
    /// (`auth.credentials_unreadable`).
    #[error("credentials file unreadable")]
    CredentialsUnreadable {
        /// The file, when the credentials come from a file.
        path: Option<PathBuf>,
    },
    /// 401 even after a refresh (`auth.unauthorized`).
    #[error("the API server refused the credentials (401)")]
    Unauthorized,
    /// The kubeconfig user asks for an unsupported method (`auth.oidc_unsupported` or
    /// `auth.provider_unsupported`).
    #[error("unsupported authentication method {name}")]
    Unsupported {
        /// `oidc`, `gcp`, `basic-auth`, ...
        name: String,
    },
}

impl HasCode for AuthError {
    fn code(&self) -> Code {
        match self {
            AuthError::PluginNotFound { .. } => Code::AuthPluginNotFound,
            AuthError::PluginTimeout { .. } => Code::AuthPluginTimeout,
            AuthError::PluginFailed { .. } => Code::AuthPluginFailed,
            AuthError::PluginNeedsTty { .. } => Code::AuthPluginNeedsTty,
            AuthError::PluginInvalidOutput { .. } => Code::AuthPluginInvalidOutput,
            AuthError::PluginCancelled { .. } => Code::AuthPluginCancelled,
            AuthError::PluginNotApproved { .. } => Code::AuthPluginNotApproved,
            AuthError::CredentialsExpired { .. } => Code::AuthCredentialsExpired,
            AuthError::CredentialsUnreadable { .. } => Code::AuthCredentialsUnreadable,
            AuthError::Unauthorized => Code::AuthUnauthorized,
            AuthError::Unsupported { name } if name == "oidc" => Code::AuthOidcUnsupported,
            AuthError::Unsupported { .. } => Code::AuthProviderUnsupported,
        }
    }

    fn params(&self) -> Params {
        match self {
            AuthError::PluginNotFound {
                plugin,
                path_source,
            } => params_of([
                (param::PLUGIN, Some(plugin.clone())),
                (param::PATH, path_source.clone()),
            ]),
            AuthError::PluginTimeout { plugin, seconds } => params_of([
                (param::PLUGIN, Some(plugin.clone())),
                (param::SECONDS, Some(seconds.to_string())),
            ]),
            AuthError::PluginFailed { plugin, exit_code } => params_of([
                (param::PLUGIN, Some(plugin.clone())),
                (param::EXIT_CODE, exit_code.map(|code| code.to_string())),
            ]),
            AuthError::PluginNeedsTty { plugin }
            | AuthError::PluginInvalidOutput { plugin }
            | AuthError::PluginCancelled { plugin }
            | AuthError::PluginNotApproved { plugin } => {
                params_of([(param::PLUGIN, Some(plugin.clone()))])
            }
            AuthError::CredentialsExpired { plugin } => {
                params_of([(param::PLUGIN, plugin.clone())])
            }
            AuthError::CredentialsUnreadable { path } => params_of([(
                param::PATH,
                path.as_ref().map(|path| path.display().to_string()),
            )]),
            AuthError::Unauthorized => Params::new(),
            AuthError::Unsupported { name } => params_of([(param::NAME, Some(name.clone()))]),
        }
    }
}

/// A source that always gives the same credentials: anonymous access, a fixed token in
/// tests, or credentials obtained elsewhere.
#[derive(Debug)]
pub struct StaticCredentialSource {
    credentials: Credentials,
    progress: watch::Sender<AuthProgress>,
}

impl StaticCredentialSource {
    /// A source that always gives `credentials`.
    pub fn new(credentials: Credentials) -> Self {
        let (progress, _) = watch::channel(AuthProgress::Idle);
        StaticCredentialSource {
            credentials,
            progress,
        }
    }

    /// Anonymous access.
    pub fn anonymous() -> Self {
        StaticCredentialSource::new(Credentials::anonymous())
    }
}

impl CredentialSource for StaticCredentialSource {
    fn current(&self) -> BoxFuture<'_, Result<Credentials, AuthError>> {
        let credentials = self.credentials.clone();
        Box::pin(async move { Ok(credentials) })
    }

    fn refresh(&self, _reason: RefreshReason) -> BoxFuture<'_, Result<Credentials, AuthError>> {
        self.current()
    }

    fn cancel(&self) {}

    fn progress(&self) -> watch::Receiver<AuthProgress> {
        self.progress.subscribe()
    }
}

#[cfg(test)]
mod tests {
    use secrecy::ExposeSecret;

    use super::*;

    #[test]
    fn debug_hides_tokens_keys_and_stderr() {
        let mut credentials = Credentials::bearer("witness-token");
        credentials.client_identity = Some(ClientIdentity {
            certificate_pem: SecretString::from("witness-cert"),
            key_pem: SecretString::from("witness-key"),
        });
        assert!(!format!("{credentials:?}").contains("witness"));
        let progress = AuthProgress::Interactive {
            plugin: "aws".to_string(),
            url: Some("https://device.example/witness".to_string()),
            device_code: Some("WITNESS-CODE".to_string()),
            stderr_tail: vec!["witness stderr".to_string()],
        };
        let debug = format!("{progress:?}");
        assert!(!debug.to_lowercase().contains("witness"), "{debug}");
        let failed = AuthProgress::Failed {
            code: Code::AuthCredentialsExpired,
            params: Params::new(),
            stderr_tail: vec![
                "witness stderr".to_string(),
                "aws sso login witness".to_string(),
            ],
        };
        let debug = format!("{failed:?}");
        assert!(!debug.to_lowercase().contains("witness"), "{debug}");
        assert!(debug.contains("stderr_lines: 2"), "{debug}");
    }

    #[test]
    fn refresh_is_needed_within_the_margin() {
        let mut credentials = Credentials::anonymous();
        assert!(!credentials.needs_refresh_at(i64::MAX - EXPIRY_MARGIN_MS));
        credentials.expires_at = Some(100_000);
        assert!(!credentials.needs_refresh_at(100_000 - EXPIRY_MARGIN_MS - 1));
        assert!(credentials.needs_refresh_at(100_000 - EXPIRY_MARGIN_MS));
    }

    #[test]
    fn errors_carry_their_code_and_names_only() {
        let error = AuthError::PluginTimeout {
            plugin: "aws".to_string(),
            seconds: 30,
        };
        assert_eq!(error.code(), Code::AuthPluginTimeout);
        assert_eq!(
            error.params().get(param::SECONDS).map(String::as_str),
            Some("30")
        );
        let oidc = AuthError::Unsupported {
            name: "oidc".to_string(),
        };
        assert_eq!(oidc.code(), Code::AuthOidcUnsupported);
    }

    #[tokio::test]
    async fn static_source_gives_its_credentials() {
        let source = StaticCredentialSource::new(Credentials::bearer("t0ken"));
        let credentials = source.current().await.unwrap();
        assert_eq!(credentials.bearer.unwrap().expose_secret(), "t0ken");
        assert_eq!(*source.progress().borrow(), AuthProgress::Idle);
    }
}
