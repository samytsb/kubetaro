//! A debug container: the container the app adds to a Pod to open a shell beside one whose
//! image has none. Rules T7 to T12 of `docs/behaviour.md`.
//!
//! # The write
//!
//! One `PATCH` of `pods/<name>/ephemeralcontainers`, a strategic merge as `kubectl debug`
//! sends: the list is merged by name, so it holds the new container only. It carries the uid
//! the popup showed, and the uid of the answer is compared with it. No retry: a request
//! without an answer may have been applied ([`DebugEnd::NoAnswer`]).
//!
//! The rights are those of the `general` profile of kubectl (`SYS_PTRACE`), or of its
//! `restricted` one, to which a user is added: without one, an image that runs as root would
//! be refused by the Node (`runAsNonRoot`).
//!
//! # Why the shell is not its main program
//!
//! `kubectl debug` attaches to a shell with a terminal, and that shell stays in the Pod when
//! the connection is lost: the container runtimes do not close the input of a program with a
//! terminal, whatever `stdinOnce` says, and do not end an `exec` whose client is gone. Here the
//! main program is [`keeper`]: without a terminal, it reads a sign of the app every
//! [`crate::exec_stream::lifeline::BEAT`] over an `attach`, and ends when its input closes or
//! after [`SILENCE_SECONDS`] without a sign. The shell is an `exec` beside it, and the runtime
//! kills what is left in a container whose main program ended. So a container nobody ever
//! attached to (the app quit just after the write) ends too.
//!
//! # The wait
//!
//! The Pod is read once a second, then every two seconds, for [`START_LIMIT`] at most. What
//! the Node says of the container decides ([`pod`]): it runs, it cannot, or not yet.

mod pod;

use std::time::Duration;

use http::{Method, StatusCode};
use kd_api::debug_shell::{DebugEnd, DebugPod, START_MINUTES};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::time::Instant;

use self::pod::{PodSeen, Progress};
use crate::confirmed::{
    JSON_MEDIA_TYPE, MAX_OBJECT_BYTES, REQUEST_DEADLINE, WriteObject, json_request,
};
use crate::delete::{MAX_STATUS_BODY_BYTES, status_message};
use crate::edit::refused_by_a_rule;
use crate::exec_stream::protocol::said;
use crate::live::{ApiRequest, ApiTransport, TransportError};

/// The seconds without a sign of the app after which the container ends.
pub const SILENCE_SECONDS: u32 = 90;

/// How long the container may take to start.
pub const START_LIMIT: Duration = Duration::from_secs(60 * START_MINUTES as u64);

/// Time between two reads of the Pod while it starts, at first.
const POLL: Duration = Duration::from_secs(1);

/// The same once [`QUICK_POLLS`] reads were made.
const SLOW_POLL: Duration = Duration::from_secs(2);

/// The reads made [`POLL`] apart.
const QUICK_POLLS: u32 = 20;

/// The reads in a row that may be lost before the cluster is said unreachable.
const LOST_READS: usize = 5;

/// The media type of a strategic merge patch.
const STRATEGIC_MERGE_PATCH: &str = "application/strategic-merge-patch+json";

/// Where a Pod is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PodPlace {
    /// Its namespace.
    pub namespace: String,
    /// Its name.
    pub pod: String,
}

/// The container to add.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebugOrder {
    /// The Pod.
    pub place: PodPlace,
    /// The uid the popup showed.
    pub uid: String,
    /// The name of the new container ([`container_name`]).
    pub name: String,
    /// Its image.
    pub image: String,
    /// The container whose processes it sees; `None` when that one does not run.
    pub target: Option<String>,
    /// The restricted rights, with this user.
    pub restricted_user: Option<i64>,
}

/// A name for a new debug container, `debugger-` and five characters as kubectl gives.
/// `None` without a random source.
pub fn container_name() -> Option<String> {
    /// No vowel nor look-alike: a name is read aloud, and spells nothing.
    const LETTERS: &[u8] = b"bcdfghjklmnpqrstvwxz2456789";
    let mut bytes = [0_u8; 5];
    getrandom::fill(&mut bytes).ok()?;
    let mut name = String::from("debugger-");
    for byte in bytes {
        name.push(char::from(LETTERS[usize::from(byte) % LETTERS.len()]));
    }
    Some(name)
}

/// The main program of a debug container, a script for `sh -c`: it reads lines until its input
/// closes, or for `seconds` without one. A `sh` whose `read` has no time limit (dash) leaves
/// its place to bash when the image has it, and else waits for the end of its input.
///
/// It starts no program while it waits: in the process namespace of another container, one that
/// ended would stay there as a zombie.
pub fn keeper(seconds: u32) -> String {
    format!(
        "trap 'exit 0' HUP INT TERM\n\
         keep='trap \"exit 0\" HUP INT TERM; while read -r -t {seconds} x; do :; done'\n\
         if (echo | read -r -t 5 x) 2>/dev/null; then eval \"$keep\"; exit 0; fi\n\
         if command -v bash >/dev/null 2>&1; then exec bash -c \"$keep\"; fi\n\
         while read -r x; do :; done\n"
    )
}

/// The body of the patch.
fn body(order: &DebugOrder) -> Value {
    let mut container = json!({
        "name": order.name,
        "image": order.image,
        "command": ["sh", "-c", keeper(SILENCE_SECONDS)],
        "stdin": true,
        "stdinOnce": true,
        "terminationMessagePolicy": "File",
        "securityContext": security(order.restricted_user),
    });
    if let Some(target) = &order.target {
        container["targetContainerName"] = json!(target);
    }
    json!({
        "metadata": {"uid": order.uid},
        "spec": {"ephemeralContainers": [container]},
    })
}

/// The rights of the container: those of kubectl, with a user for the restricted ones.
fn security(restricted_user: Option<i64>) -> Value {
    match restricted_user {
        None => json!({"capabilities": {"add": ["SYS_PTRACE"]}}),
        Some(user) => json!({
            "runAsNonRoot": true,
            "runAsUser": user,
            "allowPrivilegeEscalation": false,
            "capabilities": {"drop": ["ALL"]},
            "seccompProfile": {"type": "RuntimeDefault"},
        }),
    }
}

impl PodPlace {
    /// The path of the Pod; `None` when its names cannot go in one.
    fn path(&self) -> Option<String> {
        WriteObject {
            group: String::new(),
            version: String::from("v1"),
            plural: String::from("pods"),
            namespace: Some(self.namespace.clone()),
            name: self.pod.clone(),
            uid: String::new(),
            kind_name: String::from("Pod"),
        }
        .path()
    }
}

/// Reads the Pod for the popup of a container beside `target`.
pub async fn read(
    transport: &dyn ApiTransport,
    place: &PodPlace,
    target: &str,
) -> Result<DebugPod, DebugEnd> {
    let pod = get(transport, place).await?;
    match pod.refusal() {
        Some(refusal) => Err(refusal),
        None => Ok(pod.facts(target)),
    }
}

/// Adds the container.
pub async fn add(transport: &dyn ApiTransport, order: &DebugOrder) -> Result<(), DebugEnd> {
    let request = order.place.path().and_then(|path| {
        let path = format!("{path}/ephemeralcontainers");
        json_request(Method::PATCH, &path, STRATEGIC_MERGE_PATCH, &body(order))
    });
    let (status, body) = send(transport, request).await.map_err(|lost| match lost {
        Lost::NotMade(message) => DebugEnd::Failed {
            status: None,
            message,
        },
        Lost::NotSent => DebugEnd::Unreachable,
        Lost::NoAnswer => DebugEnd::NoAnswer,
    })?;
    if !status.is_success() {
        return Err(
            match refusal(status, &body, "patch", "pods/ephemeralcontainers") {
                DebugEnd::Policy { message, .. } => DebugEnd::Policy {
                    message,
                    restricted: order.restricted_user.is_some(),
                },
                end => end,
            },
        );
    }
    // An answer that cannot be read was a success all the same: the wait compares the uid too.
    match PodSeen::parse(&body) {
        Some(pod) if !pod.is(&order.uid) => Err(DebugEnd::PodGone),
        _ => Ok(()),
    }
}

/// Waits until the container runs.
pub async fn wait(transport: &dyn ApiTransport, order: &DebugOrder) -> Result<(), DebugEnd> {
    let deadline = Instant::now() + START_LIMIT;
    let mut said = String::new();
    let mut lost = 0;
    let mut reads = 0;
    loop {
        match get(transport, &order.place).await {
            Ok(pod) if !pod.is(&order.uid) => return Err(DebugEnd::PodGone),
            Ok(pod) => {
                lost = 0;
                match pod.progress(&order.name, &order.image) {
                    Progress::Runs => return Ok(()),
                    Progress::Over(end) => return Err(end),
                    Progress::NotYet(message) if message.is_empty() => {}
                    Progress::NotYet(message) => said = message,
                }
            }
            Err(end) if may_pass(&end) => {
                lost += 1;
                if lost == LOST_READS {
                    return Err(end);
                }
            }
            Err(end) => return Err(end),
        }
        reads += 1;
        let pause = if reads < QUICK_POLLS { POLL } else { SLOW_POLL };
        if Instant::now() + pause > deadline {
            tokio::time::sleep_until(deadline).await;
            return Err(DebugEnd::Timeout { message: said });
        }
        tokio::time::sleep(pause).await;
    }
}

/// Reads the Pod once.
async fn get(transport: &dyn ApiTransport, place: &PodPlace) -> Result<PodSeen, DebugEnd> {
    let request = place.path().and_then(|path| {
        http::Request::get(path)
            .header(http::header::ACCEPT, JSON_MEDIA_TYPE)
            .body(Vec::new())
            .ok()
    });
    let (status, body) = send(transport, request).await.map_err(|lost| match lost {
        Lost::NotMade(message) => DebugEnd::Failed {
            status: None,
            message,
        },
        // A read that had no answer changed nothing.
        Lost::NotSent | Lost::NoAnswer => DebugEnd::Unreachable,
    })?;
    if !status.is_success() {
        return Err(refusal(status, &body, "get", "pods"));
    }
    PodSeen::parse(&body).ok_or(DebugEnd::Failed {
        status: Some(status.as_u16()),
        message: String::new(),
    })
}

/// Whether the next read of the Pod may do better: a server out of reach, that starts, or that
/// has too much to do.
fn may_pass(end: &DebugEnd) -> bool {
    match end {
        DebugEnd::Unreachable => true,
        DebugEnd::Failed { status, .. } => {
            status.is_some_and(|status| status >= 500 || status == 429)
        }
        _ => false,
    }
}

/// Why a request has no answer to read.
enum Lost {
    /// It never left: the credentials, or a name that cannot go in a path.
    NotMade(String),
    /// It never reached the server.
    NotSent,
    /// The server may have had it.
    NoAnswer,
}

/// Sends `request` once: the status and the body of the answer.
async fn send(
    transport: &dyn ApiTransport,
    request: Option<ApiRequest>,
) -> Result<(StatusCode, Vec<u8>), Lost> {
    let request = request.ok_or_else(|| Lost::NotMade(String::new()))?;
    let answered = async {
        let response = transport.send(request).await?;
        let status = response.status();
        let limit = if status.is_success() {
            MAX_OBJECT_BYTES
        } else {
            MAX_STATUS_BODY_BYTES
        };
        // The status alone says whether it was applied.
        let body = response.into_body().collect_limited(limit).await;
        Ok((status, body.map(Into::into).unwrap_or_default()))
    };
    match tokio::time::timeout(REQUEST_DEADLINE, answered).await {
        Ok(Ok(answer)) => Ok(answer),
        Ok(Err(error)) => Err(match error {
            TransportError::Credentials(_) | TransportError::InvalidRequest { .. } => {
                Lost::NotMade(error.to_string())
            }
            error if error.may_have_reached_server() => Lost::NoAnswer,
            _ => Lost::NotSent,
        }),
        Err(_elapsed) => Err(Lost::NoAnswer),
    }
}

/// The parts of a refusal its message does not hold.
#[derive(Debug, Default, Deserialize)]
struct RefusalBody {
    #[serde(default)]
    details: Option<RefusalDetails>,
}

#[derive(Debug, Default, Deserialize)]
struct RefusalDetails {
    #[serde(default)]
    name: String,
    #[serde(default)]
    causes: Vec<RefusalCause>,
}

#[derive(Debug, Default, Deserialize)]
struct RefusalCause {
    #[serde(default)]
    field: String,
}

/// What the answer `status` to `verb` on `resource` means. The API server gives the same status
/// to a missing right and to a security policy: its words tell them apart.
fn refusal(status: StatusCode, body: &[u8], verb: &str, resource: &str) -> DebugEnd {
    let message = status_message(body).unwrap_or_default();
    let details = serde_json::from_slice::<RefusalBody>(body)
        .unwrap_or_default()
        .details
        .unwrap_or_default();
    let lower = message.to_lowercase();
    let says = |words: &[&str]| words.iter().any(|word| lower.contains(word));
    if says(&["static pod"]) {
        return DebugEnd::StaticPod;
    }
    let other_pod = details.causes.iter().any(|c| c.field == "metadata.uid");
    if other_pod || says(&["uid in precondition"]) {
        return DebugEnd::PodGone;
    }
    if says(&[
        "violates podsecurity",
        "admission webhook",
        "security context constraint",
        "validatingadmissionpolicy",
    ]) {
        return DebugEnd::Policy {
            message,
            restricted: false,
        };
    }
    match status {
        StatusCode::FORBIDDEN if !refused_by_a_rule(&message) => forbidden(message, verb, resource),
        // A path the server does not know: its answer names no object.
        StatusCode::NOT_FOUND if details.name.is_empty() => DebugEnd::TooOld,
        StatusCode::NOT_FOUND => DebugEnd::PodGone,
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => DebugEnd::Refused { message },
        _ => DebugEnd::Failed {
            status: Some(status.as_u16()),
            message: said(body).unwrap_or_default(),
        },
    }
}

/// A 403 whose words are `message`: the right they name, else `verb` on `resource`.
pub fn forbidden(message: String, verb: &str, resource: &str) -> DebugEnd {
    let (verb, resource) = lacking(&message).unwrap_or((verb, resource));
    DebugEnd::Forbidden {
        verb: verb.to_string(),
        resource: resource.to_string(),
        message: message.clone(),
        command: None,
    }
}

/// The verb and the resource of `User "…" cannot <verb> resource "<resource>"`.
fn lacking(message: &str) -> Option<(&str, &str)> {
    let (verb, rest) = message
        .split_once(" cannot ")?
        .1
        .split_once(" resource \"")?;
    let (resource, _) = rest.split_once('"')?;
    let word = |text: &str| {
        let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'.');
        !text.is_empty() && text.bytes().all(plain)
    };
    (word(verb) && word(resource)).then_some((verb, resource))
}

#[cfg(test)]
mod tests;
