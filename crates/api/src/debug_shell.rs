//! A shell beside a container whose image has none: a debug container, which the app adds to
//! the Pod (`pods/<name>/ephemeralcontainers`) and opens a shell in. Rules T7 to T12 of
//! `docs/behaviour.md`.
//!
//! The popup of an exec carries what was read of the Pod ([`DebugFacts`]), the UI answers
//! with what to open ([`DebugChoice`], in [`crate::Command::OpenDebugShell`]), and the tab of
//! the shell says how the container starts ([`DebugStep`]) or why it cannot ([`DebugEnd`]).

use serde::{Deserialize, Serialize};

use crate::port_forward::is_port_number;

/// The image of a debug container, until the user takes another one.
pub const DEFAULT_IMAGE: &str = "busybox:1.36";

/// The user of a container with the restricted rights when the Pod names none: the `nonroot`
/// of the distroless images, so that the processes of such a Pod can be read.
pub const NONROOT_USER: i64 = 65_532;

/// How long a debug container may take to start, download included.
pub const START_MINUTES: u32 = 5;

/// The longest name of an image, its tag and its digest included.
const MAX_IMAGE_CHARS: usize = 512;

/// The longest tag of an image.
const MAX_TAG_CHARS: usize = 128;

/// Whether `text` is the name of an image and nothing else: `[host[:port]/]path[:tag][@digest]`,
/// as the container runtimes read it. No space, no option, no address with a scheme.
pub fn is_image_name(text: &str) -> bool {
    if text.is_empty() || text.len() > MAX_IMAGE_CHARS {
        return false;
    }
    let (name, digest) = match text.split_once('@') {
        Some((name, digest)) => (name, Some(digest)),
        None => (text, None),
    };
    if !digest.is_none_or(is_digest) {
        return false;
    }
    let (host, rest) = match name.split_once('/') {
        Some((first, rest)) if is_host(first) => (Some(first), rest),
        _ => (None, name),
    };
    // Only the last part may have a tag: a `:` before a `/` is the port of a host.
    let last = rest.rfind('/').map_or(0, |slash| slash + 1);
    let (path, tag) = match rest[last..].split_once(':') {
        Some((end, tag)) => (&rest[..last + end.len()], Some(tag)),
        None => (rest, None),
    };
    host.is_none_or(host_fits) && path.split('/').all(is_path_part) && tag.is_none_or(is_tag)
}

/// Whether the first part of a name is a registry: it has a dot or a port, or is `localhost`.
fn is_host(part: &str) -> bool {
    part.contains('.') || part.contains(':') || part == "localhost"
}

fn host_fits(host: &str) -> bool {
    let (name, port) = match host.split_once(':') {
        Some((name, port)) => (name, Some(port)),
        None => (host, None),
    };
    let label = |label: &str| {
        !label.is_empty()
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    };
    name.split('.').all(label) && port.is_none_or(is_port_number)
}

/// Lower case letters and digits, with `.`, `_` and `-` between them.
fn is_path_part(part: &str) -> bool {
    let plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    let bytes = part.as_bytes();
    bytes.first().copied().is_some_and(plain)
        && bytes.last().copied().is_some_and(plain)
        && bytes
            .iter()
            .all(|b| plain(*b) || matches!(b, b'.' | b'_' | b'-'))
}

fn is_tag(tag: &str) -> bool {
    let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    tag.len() <= MAX_TAG_CHARS
        && tag.bytes().next().is_some_and(word)
        && tag.bytes().all(|b| word(b) || matches!(b, b'.' | b'-'))
}

/// `sha256:` and 64 hexadecimal digits, or another algorithm with 32 at least.
fn is_digest(digest: &str) -> bool {
    let Some((algorithm, hex)) = digest.split_once(':') else {
        return false;
    };
    let long_enough = if algorithm == "sha256" {
        hex.len() == 64
    } else {
        hex.len() >= 32
    };
    is_path_part(algorithm)
        && long_enough
        && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// What the popup of a debug container says besides the common recap.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DebugFacts {
    /// The restricted rights, asked after a security policy refused the usual ones.
    pub restricted: bool,
    /// What the Pod says; nothing can be confirmed before it is read.
    pub pod: DebugRead,
}

impl DebugFacts {
    /// The Pod, once read, when it can take a debug container.
    pub fn ready(&self) -> Option<&DebugPod> {
        match &self.pod {
            DebugRead::Ready(pod) => Some(pod),
            DebugRead::Waiting | DebugRead::Refused(_) => None,
        }
    }
}

/// The read of the Pod, for the popup.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DebugRead {
    /// Awaited.
    #[default]
    Waiting,
    /// The Pod can take a debug container.
    Ready(DebugPod),
    /// It cannot, or it could not be read.
    Refused(DebugEnd),
}

/// What a debug container needs to know of its Pod.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DebugPod {
    /// The uid of the Pod the popup shows: a container is never added to another one.
    pub uid: String,
    /// The container aimed at runs: the new one sees its processes.
    pub joins: bool,
    /// The user of the restricted rights.
    pub user: i64,
    /// The debug containers of the Pod that run now, the oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub running: Vec<DebugContainer>,
}

/// A debug container that runs.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DebugContainer {
    /// Its name.
    pub name: String,
    /// Its image.
    pub image: String,
}

/// Which button of the popup was pressed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DebugChoice {
    /// Add a container with this image, and open a shell in it.
    Add {
        /// The image, as the field of the popup shows it.
        image: String,
    },
    /// Open a shell in a debug container that runs already.
    Enter {
        /// Its name, one of [`DebugPod::running`].
        container: String,
    },
}

/// What makes a shell of the panel a debug shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebugShell {
    /// The container it is beside.
    pub target: String,
    /// The image of the container it runs in.
    pub image: String,
    /// The container has the restricted rights.
    pub restricted: bool,
    /// The app started the container: it ends with its last shell. Another one is not touched.
    pub ours: bool,
}

/// How far a debug container is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DebugStep {
    /// It is being added to the Pod.
    Adding,
    /// The Node downloads its image and starts it.
    Starting,
}

/// Why there is no shell in a debug container.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DebugEnd {
    /// The Node cannot download the image.
    Image {
        /// The image.
        image: String,
        /// What the Node said.
        message: String,
    },
    /// The image has no `sh` either.
    NoShell {
        /// The image.
        image: String,
    },
    /// The account may not (403).
    Forbidden {
        /// The right it lacks: `patch`.
        verb: String,
        /// On what: `pods/ephemeralcontainers`.
        resource: String,
        /// What the API server said.
        message: String,
        /// The command that checks the right.
        command: Option<String>,
    },
    /// A security policy of the cluster refuses the container.
    Policy {
        /// What it said.
        message: String,
        /// The container asked for the restricted rights already.
        restricted: bool,
    },
    /// The cluster does not know the debug containers (before Kubernetes 1.23).
    TooOld,
    /// The Pod is static: the kubelet of its Node runs it from a file.
    StaticPod,
    /// The Pod ended, or is being deleted.
    PodEnded,
    /// The Pod is gone, or another one took its name.
    PodGone,
    /// The Node cannot start the container.
    CannotStart {
        /// What it said.
        message: String,
    },
    /// The container ended before the app was connected to it.
    Stopped {
        /// Its exit code.
        code: i32,
    },
    /// It did not start within [`START_MINUTES`].
    Timeout {
        /// What the Node said last (empty: nothing).
        message: String,
    },
    /// The request that adds it had no answer: it may be there.
    NoAnswer,
    /// The API server could not be reached.
    Unreachable,
    /// The cluster does not know this identity (401), or a rule of the cluster refuses it (403).
    Refused {
        /// What it said (empty: nothing).
        message: String,
    },
    /// Anything else the cluster answered; or nothing was sent.
    Failed {
        /// The HTTP status of the answer, when there is one.
        status: Option<u16>,
        /// What it said (empty: nothing).
        message: String,
    },
}

impl DebugEnd {
    /// Its name, for the log: never the text of the cluster.
    pub fn name(&self) -> &'static str {
        match self {
            DebugEnd::Image { .. } => "debug_image",
            DebugEnd::NoShell { .. } => "debug_no_shell",
            DebugEnd::Forbidden { .. } => "debug_forbidden",
            DebugEnd::Policy { .. } => "debug_policy",
            DebugEnd::TooOld => "debug_too_old",
            DebugEnd::StaticPod => "debug_static_pod",
            DebugEnd::PodEnded => "debug_pod_ended",
            DebugEnd::PodGone => "debug_pod_gone",
            DebugEnd::CannotStart { .. } => "debug_cannot_start",
            DebugEnd::Stopped { .. } => "debug_stopped",
            DebugEnd::Timeout { .. } => "debug_timeout",
            DebugEnd::NoAnswer => "debug_no_answer",
            DebugEnd::Unreachable => "debug_unreachable",
            DebugEnd::Refused { .. } => "debug_refused",
            DebugEnd::Failed { .. } => "debug_failed",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_of_an_image_is_recognized() {
        let digest = format!("busybox@sha256:{}", "0a".repeat(32));
        for image in [
            DEFAULT_IMAGE,
            "alpine",
            "nicolaka/netshoot:v0.13",
            "registry.example.com/tools/debug_box:1.2.3-r0",
            "registry.example.com:5000/debug",
            "localhost:5000/a/b/c:latest",
            "123456789012.dkr.ecr.eu-west-1.amazonaws.com/ops/busybox:1.36",
            digest.as_str(),
        ] {
            assert!(is_image_name(image), "{image}");
        }
    }

    #[test]
    fn what_is_not_the_name_of_an_image_is_refused() {
        let long = "a".repeat(MAX_IMAGE_CHARS + 1);
        let long_tag = format!("busybox:{}", "a".repeat(MAX_TAG_CHARS + 1));
        for text in [
            "",
            "registry.example.com:+5000/debug",
            "registry.example.com:0/debug",
            "registry.example.com:/debug",
            " busybox",
            "busybox 1.36",
            "busybox:1.36 --privileged",
            "--image=busybox",
            "-busybox",
            "BusyBox",
            "https://registry.example.com/busybox",
            "docker://busybox",
            "busybox:",
            "busybox:a:b",
            "busybox@sha256:1234",
            "busybox@",
            "/busybox",
            "tools//busybox",
            "tools/",
            "registry.example.com:port/busybox",
            "registry.example.com:99999/busybox",
            "busybox;reboot",
            "busybox\n",
            "busybox\u{202e}",
            "{pod}",
            long.as_str(),
            long_tag.as_str(),
        ] {
            assert!(!is_image_name(text), "{text:?}");
        }
    }

    #[test]
    fn nothing_is_ready_before_the_pod_is_read() {
        let mut facts = DebugFacts::default();
        assert_eq!(facts.ready(), None);
        facts.pod = DebugRead::Refused(DebugEnd::StaticPod);
        assert_eq!(facts.ready(), None);
        facts.pod = DebugRead::Ready(DebugPod::default());
        assert!(facts.ready().is_some());
    }
}
