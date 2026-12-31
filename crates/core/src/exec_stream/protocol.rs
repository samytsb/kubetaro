//! What the messages of the stream mean (`v5.channel.k8s.io` and `v4.channel.k8s.io`).
//!
//! The first byte of a message is its channel: 0 the keys, 1 the output, 2 the errors of a
//! program without a terminal, 3 how the program ended (a Kubernetes `Status`), 4 the size of
//! the terminal; 255 closes a channel (v5). The server opens the stream with one empty
//! message on each of its channels.

use http::StatusCode;
use kd_api::pod_shell::{ShellEnd, TerminalSize};
use kd_api::text::display_safe;
use serde::Deserialize;

use crate::delete::status_message;
use crate::edit::refused_by_a_rule;
use crate::model::text::clean_message;

/// The versions the app speaks, the newest first.
pub const SUBPROTOCOLS: &str = "v5.channel.k8s.io, v4.channel.k8s.io";

const STDIN: u8 = 0;
const STDOUT: u8 = 1;
pub(super) const STDERR: u8 = 2;
const ERROR: u8 = 3;
const RESIZE: u8 = 4;

/// Longest text of the cluster kept, in characters (then "…").
const MAX_MESSAGE_CHARS: usize = 300;

/// The exit codes of a program that was not there, or that cannot run.
const NOT_STARTED: [i32; 2] = [126, 127];

/// The exit code of a killed program (128 + SIGKILL).
const KILLED: i32 = 137;

/// Whether the app speaks the version the server picked.
pub fn speaks(name: &str) -> bool {
    SUBPROTOCOLS.split(", ").any(|spoken| spoken == name)
}

/// Bytes for the program.
pub fn stdin(bytes: &[u8]) -> Vec<u8> {
    let mut message = Vec::with_capacity(bytes.len() + 1);
    message.push(STDIN);
    message.extend_from_slice(bytes);
    message
}

/// The size of the terminal.
pub fn resize(size: TerminalSize) -> Vec<u8> {
    let mut message = vec![RESIZE];
    message.extend_from_slice(
        format!("{{\"Width\":{},\"Height\":{}}}", size.cols, size.rows).as_bytes(),
    );
    message
}

/// A message of the server.
#[derive(Debug, PartialEq, Eq)]
pub enum FromServer<'a> {
    /// What the program wrote.
    Output(&'a [u8]),
    /// The program ended, or never started.
    Ended(Status),
}

/// Reads a message; `None` for one that says nothing (the empty ones of the start, an unknown
/// channel, the end of the output).
pub fn read(message: &[u8]) -> Option<FromServer<'_>> {
    let (channel, content) = message.split_first()?;
    if content.is_empty() {
        return None;
    }
    match *channel {
        STDOUT | STDERR => Some(FromServer::Output(content)),
        ERROR => Some(FromServer::Ended(
            serde_json::from_slice(content).unwrap_or_else(|_| Status {
                message: Some(String::from_utf8_lossy(content).into_owned()),
                ..Status::default()
            }),
        )),
        _ => None,
    }
}

/// How the program ended, as the server says it: the few fields of a `Status` that matter.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Status {
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    code: Option<u16>,
    #[serde(default)]
    details: Option<Details>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
struct Details {
    #[serde(default)]
    causes: Vec<Cause>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
struct Cause {
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    message: Option<String>,
}

impl Status {
    /// The exit code of the program, when it ran.
    fn exit_code(&self) -> Option<i32> {
        if self.status.as_deref() == Some("Success") {
            return Some(0);
        }
        if self.reason.as_deref() != Some("NonZeroExitCode") {
            return None;
        }
        self.details
            .iter()
            .flat_map(|details| &details.causes)
            .find(|cause| cause.reason.as_deref() == Some("ExitCode"))
            .and_then(|cause| cause.message.as_deref()?.trim().parse().ok())
    }

    /// What it means. `typed`: the user sent something to the program. A shell gives back the
    /// code of its last command, so 127 after a typo is not a missing shell.
    pub fn into_end(self, typed: bool) -> ShellEnd {
        match self.exit_code() {
            Some(KILLED) => return ShellEnd::Killed,
            Some(code) if NOT_STARTED.contains(&code) && !typed => return ShellEnd::NoProgram,
            Some(code) => return ShellEnd::Exited { code },
            None => {}
        }
        let status = self.code.and_then(|code| StatusCode::from_u16(code).ok());
        failure(status, self.message.as_deref())
    }
}

/// What an answer that opens nothing means. The API server gives a `Status`, or hands on what
/// the kubelet wrote.
pub fn not_opened(status: StatusCode, body: &[u8]) -> ShellEnd {
    failure(Some(status), said(body).as_deref())
}

/// What the cluster wrote in the body of an error: the message of a `Status`, else a plain
/// text. A page and any other data are not said: a proxy wrote them.
pub(crate) fn said(body: &[u8]) -> Option<String> {
    let plain = || {
        let text = String::from_utf8_lossy(body);
        let text = text.trim();
        (!text.starts_with(['<', '{', '['])).then(|| clean(text))
    };
    status_message(body).or_else(plain)
}

/// What a failure means: the status of the answer, when there is one, and its text. The
/// container runtimes only have their words to say what is wrong, so these are read too.
fn failure(status: Option<StatusCode>, message: Option<&str>) -> ShellEnd {
    let message = clean(message.unwrap_or_default());
    // The words of a gateway are about itself, and those of an API server that does not reach the
    // kubelet about the way there: neither speaks of the container.
    let elsewhere = matches!(
        status,
        Some(
            StatusCode::BAD_GATEWAY | StatusCode::SERVICE_UNAVAILABLE | StatusCode::GATEWAY_TIMEOUT
        )
    ) || message.contains("error dialing backend");
    let says = |words: &[&str]| {
        let lower = message.to_lowercase();
        !elsewhere && words.iter().any(|word| lower.contains(word))
    };
    match status {
        Some(StatusCode::UNAUTHORIZED) => return ShellEnd::Refused { message },
        Some(StatusCode::FORBIDDEN) if refused_by_a_rule(&message) => {
            return ShellEnd::Refused { message };
        }
        Some(StatusCode::FORBIDDEN) => return ShellEnd::Forbidden { message },
        Some(StatusCode::NOT_FOUND) => return ShellEnd::NotRunning,
        _ => {}
    }
    if says(&["executable file not found", "no such file or directory"]) {
        return ShellEnd::NoProgram;
    }
    if says(NOT_RUNNING) {
        return ShellEnd::NotRunning;
    }
    ShellEnd::Failed {
        status: status.map(|status| status.as_u16()),
        message,
    }
}

/// How the API server, the kubelet and the container runtimes say that nothing runs there.
const NOT_RUNNING: &[&str] = &[
    "container not found",
    "in a completed pod",
    "is not running",
    "container is not created or running",
    // containerd: `container is in CONTAINER_EXITED state`.
    "container is in container_",
    "does not have a host assigned",
];

/// A text of the cluster without its secrets, safe to show, on one line and not too long.
pub(crate) fn clean(message: &str) -> String {
    let safe = display_safe(&clean_message(message.trim())).into_owned();
    match safe.char_indices().nth(MAX_MESSAGE_CHARS) {
        Some((end, _)) => format!("{}…", &safe[..end]),
        None => safe,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn end(status: &str, typed: bool) -> ShellEnd {
        let mut message = vec![ERROR];
        message.extend_from_slice(status.as_bytes());
        match read(&message) {
            Some(FromServer::Ended(status)) => status.into_end(typed),
            other => panic!("not an end: {other:?}"),
        }
    }

    fn exit(code: i32) -> String {
        format!(
            r#"{{"metadata":{{}},"status":"Failure","message":"command terminated with non-zero exit code: exit status {code}","reason":"NonZeroExitCode","details":{{"causes":[{{"reason":"ExitCode","message":"{code}"}}]}}}}"#
        )
    }

    #[test]
    fn what_is_sent_starts_with_its_channel() {
        assert_eq!(stdin(b"ls\r"), b"\x00ls\r");
        assert_eq!(
            resize(TerminalSize {
                cols: 120,
                rows: 30
            }),
            b"\x04{\"Width\":120,\"Height\":30}"
        );
    }

    #[test]
    fn the_output_is_read_and_the_empty_messages_of_the_start_are_not_an_end() {
        assert_eq!(read(b"\x01/ # "), Some(FromServer::Output(b"/ # ")));
        assert_eq!(read(b"\x02oops"), Some(FromServer::Output(b"oops")));
        for nothing in [&b""[..], b"\x01", b"\x02", b"\x03", b"\xff\x01", b"\x09x"] {
            assert_eq!(read(nothing), None, "{nothing:?}");
        }
    }

    #[test]
    fn only_the_versions_asked_for_are_spoken() {
        assert!(speaks("v5.channel.k8s.io"));
        assert!(speaks("v4.channel.k8s.io"));
        assert!(!speaks("channel.k8s.io"));
        assert!(!speaks(""));
    }

    #[test]
    fn the_end_of_a_program_gives_its_code() {
        assert_eq!(
            end(r#"{"metadata":{},"status":"Success"}"#, true),
            ShellEnd::Exited { code: 0 }
        );
        assert_eq!(end(&exit(130), true), ShellEnd::Exited { code: 130 });
        assert_eq!(end(&exit(137), true), ShellEnd::Killed);
    }

    #[test]
    fn a_typo_before_exit_is_not_an_image_without_a_shell() {
        assert_eq!(end(&exit(127), false), ShellEnd::NoProgram);
        assert_eq!(end(&exit(127), true), ShellEnd::Exited { code: 127 });
    }

    #[test]
    fn an_image_without_the_shell_is_recognized_in_the_words_of_the_runtime() {
        // containerd, then the same through runc with a path.
        for message in [
            r#"Internal error occurred: error executing command in container: failed to exec in container: failed to start exec \"9d\": OCI runtime exec failed: exec failed: unable to start container process: exec: \"sh\": executable file not found in $PATH: unknown"#,
            r#"exec failed: unable to start container process: exec: \"/bin/bash\": stat /bin/bash: no such file or directory"#,
        ] {
            let status = format!(
                r#"{{"metadata":{{}},"status":"Failure","message":"{message}","reason":"InternalError","code":500}}"#
            );
            assert_eq!(end(&status, false), ShellEnd::NoProgram);
        }
    }

    #[test]
    fn a_refusal_says_what_can_be_done_about_it() {
        let refused =
            |status: u16, message: &str| failure(StatusCode::from_u16(status).ok(), Some(message));
        let forbidden = r#"pods "api-0" is forbidden: User "sam" cannot get resource "pods/exec""#;
        assert_eq!(
            refused(403, forbidden),
            ShellEnd::Forbidden {
                message: forbidden.to_string()
            }
        );
        // A 403 that names no right: a quota, a policy.
        let policy =
            r#"admission webhook "exec.example.com" denied the request: api is not running shells"#;
        assert_eq!(
            refused(403, policy),
            ShellEnd::Refused {
                message: policy.to_string()
            }
        );
        assert_eq!(
            failure(Some(StatusCode::FORBIDDEN), None),
            ShellEnd::Forbidden {
                message: String::new()
            }
        );
        assert_eq!(
            refused(404, r#"pods "api-0" not found"#),
            ShellEnd::NotRunning
        );
        assert_eq!(
            refused(
                400,
                "cannot exec into a container in a completed pod; current phase is Succeeded"
            ),
            ShellEnd::NotRunning
        );
        assert_eq!(
            refused(
                500,
                r#"unable to upgrade connection: container not found ("app")"#
            ),
            ShellEnd::NotRunning
        );
        // Only a 401 and a 403 are a refusal.
        assert_eq!(
            refused(401, "Unauthorized"),
            ShellEnd::Refused {
                message: String::from("Unauthorized")
            }
        );
        assert_eq!(
            refused(500, "error dialing backend: No agent available"),
            ShellEnd::Failed {
                status: Some(500),
                message: String::from("error dialing backend: No agent available")
            }
        );
        assert_eq!(
            failure(Some(StatusCode::BAD_GATEWAY), None),
            ShellEnd::Failed {
                status: Some(502),
                message: String::new()
            }
        );
    }

    #[test]
    fn a_text_of_the_cluster_is_cleaned_and_cut() {
        let long = format!("bad\u{202e}\u{1b}[31m{}", "x".repeat(400));
        let ShellEnd::Failed { message, .. } = failure(Some(StatusCode::BAD_GATEWAY), Some(&long))
        else {
            panic!("a failure");
        };
        assert!(message.starts_with("badxxx"), "{message}");
        assert_eq!(message.chars().count(), MAX_MESSAGE_CHARS + 1);
    }

    #[test]
    fn a_last_word_that_is_not_a_status_is_shown_as_it_is() {
        assert_eq!(
            end("the node is gone", true),
            ShellEnd::Failed {
                status: None,
                message: String::from("the node is gone")
            }
        );
    }
}
