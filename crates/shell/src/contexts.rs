//! The context list of the context picker.
//!
//! The live host ([`crate::live::LiveHost`]) and the no-context start
//! ([`crate::live::NoContextHost`]) fill [`ContextEntry`] from the merged kubeconfig,
//! without any network access.
//!
//! Two marks are kept apart: [`ContextEntry::current`] is the context the app has open
//! (none before a pick), [`ContextEntry::kubeconfig_current`] the `current-context` of
//! the kubeconfig (the `current-context` chip), which the launch rule opens once the
//! first launch is over, when listed and supported ([`crate::launch`]).

use kd_api::UnixMillis;

use crate::environment::Env;

/// One line of the context picker: name (mono), server host, auth type and cache state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextEntry {
    /// Context name, shown in mono.
    pub name: String,
    /// Host and port of the API server (no scheme, no path).
    pub server: String,
    /// How the context authenticates.
    pub auth: AuthKind,
    /// Default namespace of the context, if any.
    pub namespace: Option<String>,
    /// When the local cache of this context was last written ("hier", "il y a 3 jours",
    /// "17/11"); `None` shows "jamais". A context has a cache once it was opened in this
    /// app: the picker's "last opened" column and its Recent group.
    pub cached_at: Option<UnixMillis>,
    /// The context the app has open (the "open" chip): the context of the running
    /// host. No entry is current before a pick ([`crate::live::NoContextHost`]).
    pub current: bool,
    /// The `current-context` of the kubeconfig (the `current-context` chip, highlighted
    /// first in the picker). Opened at launch once the first launch is over, when
    /// listed and supported ([`crate::launch`]).
    pub kubeconfig_current: bool,
    /// The environment label: the override set in the picker, else the guess
    /// ([`crate::environment`]). A label only: nothing depends on it.
    pub env: Env,
    /// `env` is the guess from the name and the server host (no override).
    pub env_guessed: bool,
    /// The name to type in the confirmation dialog of a dangerous action: the short
    /// cluster name extracted by format (EKS, GKE, eksctl), or the full context name when
    /// the format is unknown or another context has the same short name.
    pub short_name: String,
}

/// The authentication of a context, as the picker shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthKind {
    /// An exec credential plugin.
    Exec {
        /// The plugin command name (`aws`, `gke-gcloud-auth-plugin`, `kubelogin`).
        plugin: String,
    },
    /// A bearer token.
    Token,
    /// A client certificate.
    ClientCertificate,
    /// `auth-provider: oidc`, not supported.
    Oidc,
    /// No credentials at all.
    Anonymous,
    /// Another method the app does not support (another auth provider, basic auth,
    /// impersonation).
    Unsupported {
        /// The method (`gcp`, `basic-auth`, `impersonation`).
        name: String,
    },
}

impl AuthKind {
    /// The catalog key of the label (`kd_catalog::keys::AUTH_KIND_*`); the exec label
    /// takes the `plugin` placeholder.
    pub fn catalog_key(&self) -> &'static str {
        match self {
            AuthKind::Exec { .. } => "auth_kind.exec",
            AuthKind::Token => "auth_kind.token",
            AuthKind::ClientCertificate => "auth_kind.client_certificate",
            AuthKind::Oidc => "auth_kind.oidc",
            AuthKind::Anonymous => "auth_kind.anonymous",
            AuthKind::Unsupported { .. } => "auth_kind.unsupported",
        }
    }

    /// Whether the app can connect with this method (the picker greys the others).
    pub fn is_supported(&self) -> bool {
        !matches!(self, AuthKind::Oidc | AuthKind::Unsupported { .. })
    }

    /// The method name of an unsupported method, for the `name` placeholder.
    pub fn unsupported_name(&self) -> Option<&str> {
        match self {
            AuthKind::Unsupported { name } => Some(name),
            _ => None,
        }
    }

    /// The plugin name of an exec context.
    pub fn plugin(&self) -> Option<&str> {
        match self {
            AuthKind::Exec { plugin } => Some(plugin),
            _ => None,
        }
    }
}
