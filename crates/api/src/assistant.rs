//! The cluster assistant: a chat panel that answers questions about the open context.
//!
//! The loop runs in the live host of the open context. The model is an OpenAI-compatible
//! server the user chooses. The assistant **reads and proposes, never acts**: its tools are
//! read-only, and its two proposal tools only show a card ([`Proposal`]). A click on the card
//! sends the usual [`crate::Command::RequestProtectedAction`] or
//! [`crate::Command::RequestPortForward`]; the assistant itself never confirms anything.
//!
//! The flow of one question:
//!
//! 1. [`crate::Command::AssistantAsk`] (numbered by the UI with an [`AssistantTurn`]).
//! 2. [`crate::Event::AssistantStarted`] once the question is accepted, then in any order
//!    [`crate::Event::AssistantText`] (text to append), [`crate::Event::AssistantTool`] (a
//!    read: `Running`, then `Done` or `Failed`) and [`crate::Event::AssistantProposal`].
//! 3. [`crate::Event::AssistantTurnEnded`], always the last event of a turn (also when the
//!    question is refused before it starts).
//!
//! The API key is never in a command or an event.

use serde::{Deserialize, Serialize};

use crate::codes::{Code, Params};
use crate::key::ObjectKey;

/// The most characters of one question (the UI caps the composer).
pub const MAX_QUESTION_CHARS: usize = 4_000;

/// One question of a conversation, numbered by the UI (strictly increasing for the life of
/// the window, never reset on a context switch).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct AssistantTurn(pub u32);

/// One tool call of a turn, numbered by the host from 0 in the order the calls arrive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ToolCallId(pub u16);

/// What a tool read, for the compact line of the panel. Kind names are the resolved English
/// names (`Pod`, `ExternalSecret`, `Deployment`); every string is display-safe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "tool", rename_all = "snake_case")]
pub enum ToolRead {
    /// `list_objects`: rows the app already holds.
    List {
        /// The kind listed.
        kind: String,
        /// Only this namespace, or every namespace held.
        namespace: Option<String>,
    },
    /// `get_object`: one object as YAML.
    Object {
        /// The kind of the object.
        kind: String,
        /// Its namespace (`None` for a cluster-scoped kind).
        namespace: Option<String>,
        /// Its name.
        name: String,
    },
    /// `get_events` of one object.
    ObjectEvents {
        /// The kind of the object.
        kind: String,
        /// Its namespace (`None` for a cluster-scoped kind).
        namespace: Option<String>,
        /// Its name.
        name: String,
    },
    /// `get_events` of a namespace (or of the whole context): the held Warning events.
    ScopeEvents {
        /// The namespace, or `None` for the whole context.
        namespace: Option<String>,
    },
    /// `get_pod_logs`: the last lines of one container log.
    Logs {
        /// The namespace of the Pod.
        namespace: String,
        /// The Pod.
        pod: String,
        /// The container read.
        container: String,
        /// The lines asked.
        lines: u16,
        /// The run before the last restart.
        previous: bool,
    },
    /// `get_why`: the "Why?" chain of a Pod or an ExternalSecret.
    Why {
        /// `Pod` or `ExternalSecret`.
        kind: String,
        /// Its namespace.
        namespace: String,
        /// Its name.
        name: String,
    },
    /// `list_issues`: the open issues of the context.
    Issues,
}

/// The state of one tool line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ToolState {
    /// The read is running.
    Running,
    /// `chars`: characters sent to the model; `hidden`: values redacted in them.
    Done {
        /// Characters sent to the model.
        chars: u32,
        /// Values redacted in them.
        hidden: u32,
    },
    /// The read failed; the model got an error sentence.
    Failed {
        /// Why.
        code: Code,
        /// Its parameters.
        params: Params,
    },
}

/// A card the assistant proposes. Nothing happens until the user opens the usual dialog
/// from it and confirms there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "proposal", rename_all = "snake_case")]
pub enum Proposal {
    /// Delete one object: the card asks for the confirmation popup of the delete (the
    /// user confirms there, never the assistant).
    Delete {
        /// The object.
        object: ObjectKey,
        /// The resolved English kind name.
        kind_name: String,
        /// One display-safe, redacted sentence (at most 300 characters).
        reason: String,
    },
    /// Open a port-forward: the card opens the port-forward dialog.
    PortForward {
        /// A Pod, Service, Deployment or StatefulSet.
        object: ObjectKey,
        /// The resolved English kind name.
        kind_name: String,
        /// The port of the object to propose.
        remote_port: u16,
        /// The local port to propose.
        local_port: Option<u16>,
        /// One display-safe, redacted sentence (at most 300 characters).
        reason: String,
    },
}

/// How a turn ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "end", rename_all = "snake_case")]
pub enum TurnEnd {
    /// The model answered.
    Done,
    /// The user stopped the turn.
    Stopped,
    /// The answer stopped early (`finish_reason: length`, the 64 KiB cap, or a stream that
    /// ended without `[DONE]` nor a finish reason).
    Cut,
    /// The model still asked for tools after `rounds` tool rounds.
    TooManySteps {
        /// The tool rounds run.
        rounds: u8,
    },
    /// The turn failed (or was refused before it started).
    Failed {
        /// Why: an `assistant.*` code.
        code: Code,
        /// Its parameters.
        params: Params,
    },
}

/// The answer to [`crate::Command::AssistantTest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum TestResult {
    /// The server answered a tiny request with tools.
    Ok,
    /// The test failed.
    Failed {
        /// Why: an `assistant.*` code.
        code: Code,
        /// Its parameters.
        params: Params,
    },
}
