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
//!    or `stopped`. There is no reconnection: a lost connection ends the forward.
//!
//! Kinds and states stay in English in the UI (they are Kubernetes words).

use serde::{Deserialize, Serialize};

use crate::codes::{Code, Params};
use crate::key::{Kind, ObjectKey};
use crate::resources::ResourceId;

/// The most forwards the host holds (running and ended).
pub const MAX_FORWARDS: usize = 20;

/// The most declared ports a request carries.
pub const MAX_PORTS: usize = 20;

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
    /// The process ended by itself or never listened.
    Failed {
        /// Why (`port_forward.*`).
        code: Code,
        /// Its parameters.
        params: Params,
        /// The last sanitized stderr lines of kubectl.
        stderr: Vec<String>,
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
            ForwardState::Failed { .. } => "Failed",
            ForwardState::Stopped => "Stopped",
        }
    }

    /// Whether the process runs (starting or active).
    pub fn is_running(&self) -> bool {
        matches!(self, ForwardState::Starting | ForwardState::Active)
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

/// The URL of a local port: always `http://127.0.0.1:<port>`.
pub fn local_url(port: u16) -> String {
    format!("http://127.0.0.1:{port}")
}

/// Whether `port` can be a remote port (1 to 65535).
pub fn valid_remote(port: u16) -> bool {
    port >= 1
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
        assert_eq!(local_url(8080), "http://127.0.0.1:8080");
        assert!(!valid_local(80) && valid_local(1024) && valid_remote(80) && !valid_remote(0));
        let failed = ForwardState::Failed {
            code: Code::PortForwardLostConnection,
            params: Params::new(),
            stderr: Vec::new(),
        };
        assert!(!failed.is_running() && ForwardState::Starting.is_running());
        let json = serde_json::to_string(&failed).unwrap_or_default();
        assert!(json.contains(r#""state":"failed""#), "{json}");
    }
}
