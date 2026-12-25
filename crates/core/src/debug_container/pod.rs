//! What the Pod says of its debug containers, and of the one the app starts.

use kd_api::debug_shell::{DebugContainer, DebugEnd, DebugPod, NONROOT_USER};
use serde::Deserialize;

use crate::exec_stream::protocol::clean;

/// The annotation of the mirror of a static Pod.
const MIRROR: &str = "kubernetes.io/config.mirror";

/// What the Node says when it cannot have the image.
const IMAGE_REASONS: [&str; 7] = [
    "ErrImagePull",
    "ImagePullBackOff",
    "ErrImageNeverPull",
    "InvalidImageName",
    "ImageInspectError",
    "RegistryUnavailable",
    "SignatureValidationFailed",
];

/// What it says when the container cannot start.
const START_REASONS: [&str; 6] = [
    "CreateContainerConfigError",
    "CreateContainerError",
    "PreCreateHookError",
    "PreStartHookError",
    "PostStartHookError",
    "RunContainerError",
];

/// The exit codes of a program that could not be started.
const NOT_STARTED: [i32; 2] = [127, 128];

/// The parts of a Pod read here.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct PodSeen {
    #[serde(default)]
    metadata: Metadata,
    #[serde(default)]
    spec: Spec,
    #[serde(default)]
    status: Status,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Metadata {
    #[serde(default)]
    uid: String,
    deletion_timestamp: Option<String>,
    annotations: Option<std::collections::BTreeMap<String, String>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Spec {
    security_context: Option<SecurityContext>,
    containers: Option<Vec<Container>>,
    init_containers: Option<Vec<Container>>,
    ephemeral_containers: Option<Vec<Container>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Container {
    #[serde(default)]
    name: String,
    #[serde(default)]
    image: String,
    security_context: Option<SecurityContext>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SecurityContext {
    run_as_user: Option<i64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Status {
    phase: Option<String>,
    container_statuses: Option<Vec<ContainerStatus>>,
    init_container_statuses: Option<Vec<ContainerStatus>>,
    ephemeral_container_statuses: Option<Vec<ContainerStatus>>,
}

#[derive(Debug, Deserialize)]
struct ContainerStatus {
    #[serde(default)]
    name: String,
    #[serde(default)]
    state: State,
}

#[derive(Debug, Default, Deserialize)]
struct State {
    running: Option<serde::de::IgnoredAny>,
    waiting: Option<Waiting>,
    terminated: Option<Terminated>,
}

#[derive(Debug, Deserialize)]
struct Waiting {
    #[serde(default)]
    reason: String,
    #[serde(default)]
    message: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Terminated {
    #[serde(default)]
    exit_code: i32,
    #[serde(default)]
    reason: String,
    #[serde(default)]
    message: String,
}

/// How far the container is.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Progress {
    /// Its program runs.
    Runs,
    /// Not yet, with what the Node says of it (empty: nothing).
    NotYet(String),
    /// It never will.
    Over(DebugEnd),
}

impl PodSeen {
    /// The Pod in `body`, the JSON of the API server.
    pub(super) fn parse(body: &[u8]) -> Option<PodSeen> {
        serde_json::from_slice(body).ok()
    }

    /// Whether it is the Pod whose uid is `uid`.
    pub(super) fn is(&self, uid: &str) -> bool {
        self.metadata.uid == uid
    }

    /// Why it can take no debug container at all.
    pub(super) fn refusal(&self) -> Option<DebugEnd> {
        let annotations = self.metadata.annotations.as_ref();
        if annotations.is_some_and(|all| all.contains_key(MIRROR)) {
            return Some(DebugEnd::StaticPod);
        }
        self.is_over().then_some(DebugEnd::PodEnded)
    }

    fn is_over(&self) -> bool {
        self.metadata.deletion_timestamp.is_some()
            || matches!(self.status.phase.as_deref(), Some("Succeeded" | "Failed"))
    }

    /// What the popup of a container beside `target` needs.
    pub(super) fn facts(self, target: &str) -> DebugPod {
        DebugPod {
            joins: self.runs(target),
            user: self.user(target),
            running: self.running(),
            uid: self.metadata.uid,
        }
    }

    fn runs(&self, target: &str) -> bool {
        [
            &self.status.container_statuses,
            &self.status.init_container_statuses,
        ]
        .into_iter()
        .flatten()
        .flatten()
        .any(|status| status.name == target && status.state.running.is_some())
    }

    /// The user of the container, else the one of the Pod. Root is not one: the restricted
    /// rights refuse it.
    fn user(&self, target: &str) -> i64 {
        let of = |context: &Option<SecurityContext>| context.as_ref()?.run_as_user;
        [&self.spec.containers, &self.spec.init_containers]
            .into_iter()
            .flatten()
            .flatten()
            .find(|container| container.name == target)
            .and_then(|container| of(&container.security_context))
            .or_else(|| of(&self.spec.security_context))
            .filter(|user| *user > 0)
            .unwrap_or(NONROOT_USER)
    }

    fn running(&self) -> Vec<DebugContainer> {
        self.spec
            .ephemeral_containers
            .iter()
            .flatten()
            .filter(|container| {
                self.debug_state(&container.name)
                    .is_some_and(|state| state.running.is_some())
            })
            .map(|container| DebugContainer {
                name: container.name.clone(),
                image: container.image.clone(),
            })
            .collect()
    }

    fn debug_state(&self, name: &str) -> Option<&State> {
        self.status
            .ephemeral_container_statuses
            .iter()
            .flatten()
            .find(|status| status.name == name)
            .map(|status| &status.state)
    }

    /// How far the debug container `name`, of `image`, is.
    pub(super) fn progress(&self, name: &str, image: &str) -> Progress {
        let state = self.debug_state(name);
        if let Some(state) = state {
            if state.running.is_some() {
                return Progress::Runs;
            }
            if let Some(ended) = &state.terminated {
                return Progress::Over(ended.end(image));
            }
        }
        if self.is_over() {
            return Progress::Over(DebugEnd::PodEnded);
        }
        match state.and_then(|state| state.waiting.as_ref()) {
            Some(waiting) => waiting.progress(image),
            None => Progress::NotYet(String::new()),
        }
    }
}

impl Waiting {
    fn progress(&self, image: &str) -> Progress {
        let reason = self.reason.as_str();
        let message = clean(&self.message);
        if IMAGE_REASONS.contains(&reason) {
            return Progress::Over(DebugEnd::Image {
                image: image.to_string(),
                message,
            });
        }
        if !START_REASONS.contains(&reason) {
            return Progress::NotYet(message);
        }
        Progress::Over(if says_no_program(&message) {
            no_shell(image)
        } else {
            DebugEnd::CannotStart { message }
        })
    }
}

impl Terminated {
    fn end(&self, image: &str) -> DebugEnd {
        let message = clean(&self.message);
        if says_no_program(&message) || self.exit_code == NOT_STARTED[0] {
            return no_shell(image);
        }
        // A start that failed for another reason: the text says which.
        if self.reason == "StartError" || self.reason == "ContainerCannotRun" {
            return if message.is_empty() && NOT_STARTED.contains(&self.exit_code) {
                no_shell(image)
            } else {
                DebugEnd::CannotStart { message }
            };
        }
        DebugEnd::Stopped {
            code: self.exit_code,
        }
    }
}

fn no_shell(image: &str) -> DebugEnd {
    DebugEnd::NoShell {
        image: image.to_string(),
    }
}

/// The container runtimes only have their words to say that the image lacks a program.
fn says_no_program(message: &str) -> bool {
    let lower = message.to_lowercase();
    [
        "executable file not found",
        "no such file or directory",
        "not found in $path",
    ]
    .iter()
    .any(|words| lower.contains(words))
}
