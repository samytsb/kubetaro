//! What the incident report needs beside what its dialog holds already (rules Y of
//! `docs/behaviour.md`): the warnings the cluster wrote about the objects of a problem, the
//! container that fails, and its last log lines.
//!
//! - The dialog asks once, with [`crate::Command::Incident`], when it opens. The host answers
//!   with [`crate::Event::IncidentUpdated`]: at once with what the app follows already
//!   ([`IncidentLog::Reading`] while the log is read), then once more with the log.
//! - One request at most goes to the cluster: the last lines of one container. A second one
//!   only when the run before is not there any more.
//! - The log lines come here without what looks like a secret: the core hides it before they
//!   leave it, and each line says how many values it lost. The other texts are the ones the
//!   cluster wrote, sanitized; the report hides what looks like a secret in them too.
//!
//! No type here can hold a value of a Secret: a Secret is a name. Nothing is stored, and
//! nothing is sent anywhere.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::codes::{Code, Params};
use crate::detail::ContainerView;
use crate::key::ObjectKey;
use crate::time::UnixMillis;

/// Most objects of one question: the others are dropped.
pub const INCIDENT_MAX_OBJECTS: usize = 64;

/// Most warnings of one answer, the newest first.
pub const INCIDENT_MAX_EVENTS: usize = 30;

/// The log lines asked for.
pub const INCIDENT_LOG_LINES: u32 = 200;

/// The longest log line kept, in characters: a longer one ends with an ellipsis.
pub const INCIDENT_LOG_LINE_CHARS: usize = 1_000;

/// One object of a problem.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct IncidentObject {
    /// Which one.
    pub key: ObjectKey,
    /// Its Kubernetes kind (`Deployment`), as an Event names it.
    pub kind: String,
}

/// What the dialog asks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "ask", rename_all = "snake_case")]
pub enum IncidentRequest {
    /// The dialog opened. Replaces the question before.
    Ask {
        /// Number of the report: the answers carry it.
        id: u64,
        /// The objects of the problem, those that matter the most first: its cause, the
        /// objects it touches, those of its chain.
        objects: Vec<IncidentObject>,
        /// When it started, if known: a container that failed before then is not the one.
        since: Option<UnixMillis>,
        /// When it ended, for a resolved one: what came after is not of it.
        until: Option<UnixMillis>,
    },
    /// The dialog closed: what is being read stops. Never stale.
    Leave,
}

/// What the cluster wrote about the objects of a problem, and what its container wrote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IncidentFacts {
    /// Number of the report.
    pub id: u64,
    /// The warnings, the newest first, at most [`INCIDENT_MAX_EVENTS`].
    pub events: Vec<IncidentEvent>,
    /// How many were left out.
    pub more_events: u32,
    /// The Events of one of its namespaces cannot be read (403): that `events` is empty says
    /// nothing.
    pub events_refused: bool,
    /// The Events could not be read, for another reason: that `events` is empty says nothing.
    #[serde(default)]
    pub events_failed: bool,
    /// The container that fails.
    pub container: Option<Box<IncidentContainer>>,
    /// Its last log lines.
    pub log: IncidentLog,
}

/// One warning. The same one on several objects (the Pods of a Deployment) is one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IncidentEvent {
    /// The Kubernetes kind of the object it names.
    pub kind: String,
    /// Its namespace.
    pub namespace: Option<String>,
    /// The object of the newest one.
    pub name: String,
    /// How many objects it names, that one included.
    pub objects: u32,
    /// `reason` (`BackOff`).
    pub reason: Option<String>,
    /// `message` of the newest one, as the cluster wrote it.
    pub message: Option<String>,
    /// How many times, on all of them.
    pub count: u32,
    /// The first time.
    pub first_at: UnixMillis,
    /// The last time.
    pub last_at: UnixMillis,
}

/// The container that fails.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IncidentContainer {
    /// Its Pod.
    pub pod: ObjectKey,
    /// The container, its restarts, how it ended last, and its CPU and memory.
    pub view: ContainerView,
}

/// Where its log lines stand.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum IncidentLog {
    /// No container of the problem fails.
    NoContainer,
    /// It never started: it wrote nothing.
    NotStarted {
        /// Why, when the kubelet says so (`CreateContainerConfigError`).
        reason: Option<String>,
    },
    /// They are being read.
    Reading,
    /// They were read. Without a line, it wrote nothing.
    Read {
        /// They are of the run before the current one.
        previous: bool,
        /// The last lines, the oldest first, at most [`INCIDENT_LOG_LINES`].
        lines: Vec<IncidentLine>,
        /// It wrote more, before.
        more: bool,
    },
    /// They cannot be read.
    Failed {
        /// Why.
        code: Code,
        /// Its parameters.
        #[serde(default)]
        params: Params,
    },
}

/// One log line, without what looks like a secret. Its `Debug` form has no text.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IncidentLine {
    /// When the container wrote it.
    pub at: Option<UnixMillis>,
    /// What it wrote.
    pub text: String,
    /// The values hidden in it.
    pub hidden: u32,
}

impl fmt::Debug for IncidentLine {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("IncidentLine")
            .field("at", &self.at)
            .field("bytes", &self.text.len())
            .field("hidden", &self.hidden)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_log_line_never_shows_its_text_in_a_debug_form() {
        let line = IncidentLine {
            at: Some(1),
            text: "the card 4242 was refused".to_string(),
            hidden: 0,
        };
        let shown = format!("{line:?}");
        assert!(!shown.contains("4242"), "{shown}");
        assert!(shown.contains("bytes: 25"), "{shown}");
    }
}
