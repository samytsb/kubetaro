//! Port-forward: one local port on `127.0.0.1` to one port of a Pod, Service,
//! Deployment or StatefulSet, through `kubectl port-forward` run by the host as a
//! managed child process.
//!
//! The flow, all on the protected path (every command goes through the host):
//!
//! 1. [`crate::Command::RequestPortForward`] asks for a forward of one object (the
//!    remote and local ports are only proposals). The host checks the identity, the
//!    connection and kubectl, then reads the object once (its declared ports) and
//!    answers [`crate::Event::PortForwardConfirmation`] with a [`ForwardRequest`], or
//!    [`crate::Event::PortForwardUnavailable`].
//! 2. The dialog shows the context, the object and the two ports; "Démarrer" sends
//!    [`crate::Command::ConfirmPortForward`] with the ports chosen. The host checks them
//!    again and starts the process ([`crate::Event::PortForwardStarted`]), or answers
//!    [`crate::Event::PortForwardRejected`] (the dialog stays open).
//! 3. Each forward is a row of [`PortForward`] in the host status: `starting`, then
//!    `active` once kubectl printed `Forwarding from 127.0.0.1:<port>`, then `failed`
//!    or `stopped`. An active forward that is lost is `reconnecting`: the host runs
//!    the same command again by itself, for a few minutes at most (rule L8 of
//!    `docs/behaviour.md`), then it is `active` again, or `failed`.
//!
//! The host also keeps the forwards used before in its context from one run of the app to
//! the next ([`SavedForward`], in the host status): one of them starts again only through
//! the same request and the same dialog.
//!
//! Kinds and states stay in English in the UI (they are Kubernetes words).

use serde::{Deserialize, Serialize};

use crate::UnixMillis;
use crate::codes::{Code, Params};
use crate::key::{Kind, ObjectKey};
use crate::resources::ResourceId;

/// The most forwards the host holds (running and ended).
pub const MAX_FORWARDS: usize = 20;

/// The most declared ports a request carries.
pub const MAX_PORTS: usize = 20;

/// The most forwards used before a context keeps that are not pinned.
pub const MAX_RECENT_FORWARDS: usize = 12;

/// The most pinned forwards a context keeps.
pub const MAX_PINNED_FORWARDS: usize = 20;

/// The lowest local port the app proposes or accepts (no privileged port).
pub const MIN_LOCAL_PORT: u16 = 1024;

/// The kinds a forward can target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ForwardKind {
    /// core/v1 Pod.
    Pod,
    /// core/v1 Service: kubectl picks one of its Pods.
    Service,
    /// apps/v1 Deployment: kubectl picks one of its Pods.
    Deployment,
    /// apps/v1 StatefulSet: kubectl picks one of its Pods.
    StatefulSet,
}

impl ForwardKind {
    /// The forward kind of `kind`, or `None` when it cannot be forwarded.
    pub fn of(kind: Kind) -> Option<ForwardKind> {
        match kind {
            Kind::Pod => Some(ForwardKind::Pod),
            Kind::Resource(id) if id == ResourceId::of("", "services") => {
                Some(ForwardKind::Service)
            }
            Kind::Resource(id) if id == ResourceId::of("apps", "deployments") => {
                Some(ForwardKind::Deployment)
            }
            Kind::Resource(id) if id == ResourceId::of("apps", "statefulsets") => {
                Some(ForwardKind::StatefulSet)
            }
            _ => None,
        }
    }

    /// The kind of the object keys it forwards to: the reverse of [`ForwardKind::of`].
    pub fn object_kind(self) -> Kind {
        match self {
            ForwardKind::Pod => Kind::Pod,
            ForwardKind::Service => Kind::Resource(ResourceId::of("", "services")),
            ForwardKind::Deployment => Kind::Resource(ResourceId::of("apps", "deployments")),
            ForwardKind::StatefulSet => Kind::Resource(ResourceId::of("apps", "statefulsets")),
        }
    }

    /// The resource type of the kubectl argument (`service/api`).
    pub fn kubectl_type(self) -> &'static str {
        match self {
            ForwardKind::Pod => "pod",
            ForwardKind::Service => "service",
            ForwardKind::Deployment => "deployment",
            ForwardKind::StatefulSet => "statefulset",
        }
    }

    /// The Kubernetes kind name (`Service`), never translated.
    pub fn name(self) -> &'static str {
        match self {
            ForwardKind::Pod => "Pod",
            ForwardKind::Service => "Service",
            ForwardKind::Deployment => "Deployment",
            ForwardKind::StatefulSet => "StatefulSet",
        }
    }

    /// Whether the remote port must be one the object declares: kubectl refuses any
    /// other port of a Service. A Pod, Deployment or StatefulSet takes any port (its
    /// containers need not declare it).
    pub fn ports_must_be_declared(self) -> bool {
        self == ForwardKind::Service
    }
}

/// One TCP port the object declares.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeclaredPort {
    /// The port (`spec.ports[].port` of a Service, `containerPort` otherwise).
    pub port: u16,
    /// Its name, when it has a valid one (`http`).
    pub name: Option<String>,
    /// The local port the dialog proposes for it.
    pub local: u16,
}

/// What the confirmation dialog of a forward shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForwardRequest {
    /// The number to send back in [`crate::Command::ConfirmPortForward`].
    pub request: u64,
    /// The full context name.
    pub context: String,
    /// The confirmed identity.
    pub identity: String,
    /// The object.
    pub object: ObjectKey,
    /// Its kind.
    pub kind: ForwardKind,
    /// The TCP ports it declares (at most [`MAX_PORTS`]).
    pub ports: Vec<DeclaredPort>,
    /// The remote port the request proposed.
    pub remote_port: Option<u16>,
    /// The local port the request proposed.
    pub local_port: Option<u16>,
    /// A local port free when the request was read (the fallback).
    pub free_local: u16,
}

/// Where a forward is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ForwardState {
    /// The process runs; kubectl has not said it listens yet.
    Starting,
    /// kubectl listens on the local port.
    Active,
    /// It was active and was lost: the host runs kubectl again, now or after a pause.
    /// Nothing listens on the local port meanwhile.
    Reconnecting {
        /// When it was lost.
        since: UnixMillis,
        /// The last reason: why it was lost, then why the last run failed.
        code: Code,
        /// Its parameters.
        params: Params,
        /// The last sanitized stderr lines of kubectl.
        stderr: Vec<String>,
    },
    /// The process ended by itself or never listened, and no other run follows.
    Failed {
        /// Why (`port_forward.*`).
        code: Code,
        /// Its parameters.
        params: Params,
        /// The last sanitized stderr lines of kubectl.
        stderr: Vec<String>,
        /// How long the host tried to reconnect first (milliseconds), if it did.
        retried_for: Option<i64>,
    },
    /// Stopped by the user (or by the host going away).
    Stopped,
}

impl ForwardState {
    /// The English word of the state (shown as is).
    pub fn word(&self) -> &'static str {
        match self {
            ForwardState::Starting => "Starting",
            ForwardState::Active => "Active",
            ForwardState::Reconnecting { .. } => "Reconnecting",
            ForwardState::Failed { .. } => "Failed",
            ForwardState::Stopped => "Stopped",
        }
    }

    /// Whether it goes on: starting, active or reconnecting. It holds its local port and
    /// can be stopped.
    pub fn is_running(&self) -> bool {
        matches!(
            self,
            ForwardState::Starting | ForwardState::Active | ForwardState::Reconnecting { .. }
        )
    }

    /// Whether it was lost and the host runs it again.
    pub fn is_reconnecting(&self) -> bool {
        matches!(self, ForwardState::Reconnecting { .. })
    }
}

/// One forward of the host status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortForward {
    /// Its number in this host.
    pub id: u64,
    /// The object.
    pub object: ObjectKey,
    /// Its kind.
    pub kind: ForwardKind,
    /// The port on `127.0.0.1`.
    pub local_port: u16,
    /// The port of the object.
    pub remote_port: u16,
    /// Where it is.
    pub state: ForwardState,
}

impl PortForward {
    /// What it forwards to.
    pub fn target(&self) -> SavedTarget {
        SavedTarget {
            object: self.object.clone(),
            remote_port: self.remote_port,
        }
    }
}

/// What a forward used before leads to: a context keeps one line for each.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SavedTarget {
    /// The object.
    pub object: ObjectKey,
    /// Its port.
    pub remote_port: u16,
}

/// A forward used before in the context of the host (rule L8 of `docs/behaviour.md`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedForward {
    /// What it leads to.
    pub target: SavedTarget,
    /// The kind of its object.
    pub kind: ForwardKind,
    /// The port on `127.0.0.1` used last.
    pub local_port: u16,
    /// The user pinned it: it never leaves the list by itself.
    pub pinned: bool,
    /// The object was not found when it was looked for last.
    pub gone: bool,
}

/// The URL of a local port: always `http://127.0.0.1:<port>`.
pub fn local_url(port: u16) -> String {
    format!("http://127.0.0.1:{port}")
}

/// Whether `port` can be a remote port (1 to 65535).
pub fn valid_remote(port: u16) -> bool {
    port >= 1
}

/// Whether `text` is a port and nothing else: digits only (`parse` takes a `+` too), 1 to
/// 65535.
pub(crate) fn is_port_number(text: &str) -> bool {
    text.bytes().all(|byte| byte.is_ascii_digit()) && text.parse().is_ok_and(valid_remote)
}

/// Whether `port` can be a local port (1024 to 65535).
pub fn valid_local(port: u16) -> bool {
    port >= MIN_LOCAL_PORT
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_four_kinds_and_nothing_else_can_be_forwarded() {
        assert_eq!(ForwardKind::of(Kind::Pod), Some(ForwardKind::Pod));
        assert_eq!(
            ForwardKind::of(Kind::Resource(ResourceId::of("", "services"))),
            Some(ForwardKind::Service)
        );
        assert_eq!(
            ForwardKind::of(Kind::Resource(ResourceId::of("apps", "statefulsets"))),
            Some(ForwardKind::StatefulSet)
        );
        assert_eq!(ForwardKind::of(Kind::Secret), None);
        assert_eq!(
            ForwardKind::of(Kind::Resource(ResourceId::of("apps", "daemonsets"))),
            None
        );
        for kind in [
            ForwardKind::Pod,
            ForwardKind::Service,
            ForwardKind::Deployment,
            ForwardKind::StatefulSet,
        ] {
            assert_eq!(ForwardKind::of(kind.object_kind()), Some(kind));
        }
        assert_eq!(local_url(8080), "http://127.0.0.1:8080");
        assert!(!valid_local(80) && valid_local(1024) && valid_remote(80) && !valid_remote(0));
        let failed = ForwardState::Failed {
            code: Code::PortForwardLostConnection,
            params: Params::new(),
            stderr: Vec::new(),
            retried_for: None,
        };
        assert!(!failed.is_running() && ForwardState::Starting.is_running());
        let json = serde_json::to_string(&failed).unwrap_or_default();
        assert!(json.contains(r#""state":"failed""#), "{json}");
    }
}
