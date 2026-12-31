//! The tools of the assistant: the 8 schemas (exact JSON), the parsing and the checks of
//! their arguments, and the texts of their results.
//!
//! Six tools read, two propose. None of them writes, switches context, reads the data of a
//! Secret, starts kubectl or touches the protected actions: a proposal is only a card
//! that opens the usual dialog.
//!
//! A call whose name is unknown, whose arguments are not valid JSON or fail a check gives
//! the model `Error: <one English sentence>` as its result ([`error_result`]).

use kd_api::UnixMillis;
use kd_api::assistant::ToolRead;
use kd_api::text::display_safe;
use serde::Deserialize;
use serde_json::Value;

use super::cut_chars;

/// The tool names, in the order of the schemas.
pub const TOOL_NAMES: [&str; 8] = [
    "list_objects",
    "get_object",
    "get_events",
    "get_pod_logs",
    "get_why",
    "list_issues",
    "propose_delete",
    "propose_port_forward",
];

/// The schemas, exactly as sent in `tools`.
const SCHEMAS: [&str; 8] = [
    r#"{"type":"function","function":{"name":"list_objects","description":"List objects of one kind from what the app already holds for the current context (no new request to the cluster). Failing objects come first. At most 100 rows. If the kind is not held, the result says so.","parameters":{"type":"object","properties":{"kind":{"type":"string","description":"Kubernetes kind, for example Pod, ExternalSecret, Deployment. A plural or plural.group also works."},"namespace":{"type":"string","description":"Only this namespace. Omit for every namespace held."},"name_contains":{"type":"string","description":"Only names containing this text, case-insensitive."},"only_failing":{"type":"boolean","description":"Only objects in a warning or critical state."}},"required":["kind"],"additionalProperties":false}}}"#,
    r#"{"type":"function","function":{"name":"get_object","description":"Read one object as YAML, with the GET the app's detail view sends (a Secret in metadata form). Secrets show metadata and key names only, never values; managed fields, most annotations, literal env values and the parameters of Argo CD sources are removed.","parameters":{"type":"object","properties":{"kind":{"type":"string","description":"Kubernetes kind, for example Pod or Deployment."},"namespace":{"type":"string","description":"Namespace; omit for a cluster-scoped kind."},"name":{"type":"string","description":"Object name."}},"required":["kind","name"],"additionalProperties":false}}}"#,
    r#"{"type":"function","function":{"name":"get_events","description":"Events of one object (give kind, namespace and name), or the Warning events the app holds for one namespace (give namespace only) or for the whole context (give nothing). Newest first.","parameters":{"type":"object","properties":{"kind":{"type":"string"},"namespace":{"type":"string"},"name":{"type":"string"}},"additionalProperties":false}}}"#,
    r#"{"type":"function","function":{"name":"get_pod_logs","description":"The last lines of one container log of a Pod, read once (no follow). Without container, the app's default container. previous=true reads the run before the last restart.","parameters":{"type":"object","properties":{"namespace":{"type":"string"},"pod":{"type":"string"},"container":{"type":"string"},"previous":{"type":"boolean"},"lines":{"type":"integer","minimum":1,"maximum":200,"description":"Default 100."}},"required":["namespace","pod"],"additionalProperties":false}}}"#,
    r#"{"type":"function","function":{"name":"get_why","description":"The app's deterministic \"Why?\" chain for a Pod or an ExternalSecret: the root cause and the path to it, as Markdown.","parameters":{"type":"object","properties":{"kind":{"type":"string","enum":["Pod","ExternalSecret"]},"namespace":{"type":"string"},"name":{"type":"string"}},"required":["kind","namespace","name"],"additionalProperties":false}}}"#,
    r#"{"type":"function","function":{"name":"list_issues","description":"The open issues the app computed for the current context, most severe first, at most 50. not_read, when it is there, names the kinds the app could not read or has not read yet: their issues are missing, so an empty list does not mean that all is well.","parameters":{"type":"object","properties":{},"additionalProperties":false}}}"#,
    r#"{"type":"function","function":{"name":"propose_delete","description":"Propose that the user deletes one object. Nothing is deleted: the app shows a card, and only the user can open the app's confirmation dialog, check the object there and press Delete. You can never confirm it. Use only when deleting is the clear fix, for example a stuck Pod managed by a controller.","parameters":{"type":"object","properties":{"kind":{"type":"string"},"namespace":{"type":"string","description":"Omit for a cluster-scoped kind."},"name":{"type":"string"},"reason":{"type":"string","maxLength":300,"description":"One sentence shown to the user."}},"required":["kind","name","reason"],"additionalProperties":false}}}"#,
    r#"{"type":"function","function":{"name":"propose_port_forward","description":"Propose that the user opens a port-forward from 127.0.0.1 to a Pod, Service, Deployment or StatefulSet. Nothing is started: the app shows a card, and only the user can open the port-forward dialog and press Start.","parameters":{"type":"object","properties":{"kind":{"type":"string","enum":["Pod","Service","Deployment","StatefulSet"]},"namespace":{"type":"string"},"name":{"type":"string"},"remote_port":{"type":"integer","minimum":1,"maximum":65535},"local_port":{"type":"integer","minimum":1024,"maximum":65535},"reason":{"type":"string","maxLength":300}},"required":["kind","namespace","name","remote_port","reason"],"additionalProperties":false}}}"#,
];

/// The tool of the test request.
const PING: &str = r#"{"type":"function","function":{"name":"ping","description":"Unused test tool.","parameters":{"type":"object","properties":{},"additionalProperties":false}}}"#;

/// The 8 schemas, as the `tools` array of a request.
pub fn tool_schemas() -> Value {
    Value::Array(
        SCHEMAS
            .iter()
            .filter_map(|schema| serde_json::from_str(schema).ok())
            .collect(),
    )
}

/// The `ping` tool of the test request.
pub fn ping_schema() -> Value {
    serde_json::from_str(PING).unwrap_or(Value::Null)
}

/// The most characters of a name, a namespace or a kind.
const MAX_NAME_CHARS: usize = 253;

/// Lines of `get_pod_logs` when the model gives none.
pub const DEFAULT_LOG_LINES: u16 = 100;

/// The most lines of `get_pod_logs`.
pub const MAX_LOG_LINES: u16 = 200;

/// The result of a proposed delete.
pub const PROPOSED_DELETE: &str = "Shown to the user as a card. Nothing was deleted. Only the user can confirm, in the app's confirmation dialog.";

/// The result of a proposed port-forward.
pub const PROPOSED_PORT_FORWARD: &str = "Shown to the user as a card. Nothing was started. Only the user can start it, in the app's port-forward dialog.";

/// The result of an I/O tool without a session.
pub const OFFLINE: &str = "not connected to the cluster; only list_objects, get_events without an object, get_why and list_issues work now.";

/// The result of a call beyond [`super::Caps::CALLS_PER_ROUND`].
pub const TOO_MANY_CALLS: &str = "at most 6 tool calls per round; this call was not run.";

/// The result of a call whose arguments are longer than [`super::Caps::ARGUMENT_BYTES`].
pub const ARGUMENTS_TOO_LONG: &str = "the arguments of this call are too long; it was not run.";

/// The result of a call once the reading budget of the question is used.
pub const BUDGET_USED: &str =
    "the reading budget of this question is used; answer with what you have.";

/// The `note` of `list_objects` for a kind the app does not hold.
pub const NOT_HELD_NOTE: &str = "The app does not hold this kind now. Use get_object for one object, or ask the user to open its list in the app.";

/// `Error: <sentence>`, the result of a refused call.
pub fn error_result(sentence: &str) -> String {
    format!("Error: {sentence}")
}

/// `list_objects` arguments.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListArgs {
    /// A kind, a plural or `plural.group`.
    pub kind: String,
    /// Only this namespace.
    pub namespace: Option<String>,
    /// Only names containing this text, case-insensitive.
    pub name_contains: Option<String>,
    /// Only objects in a warning or critical state.
    pub only_failing: Option<bool>,
}

/// `get_object` arguments.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObjectArgs {
    /// A kind, a plural or `plural.group`.
    pub kind: String,
    /// The namespace, `None` for a cluster-scoped kind.
    pub namespace: Option<String>,
    /// The name.
    pub name: String,
}

/// `get_events` arguments, as sent.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEventsArgs {
    kind: Option<String>,
    namespace: Option<String>,
    name: Option<String>,
}

/// `get_events`: the events of one object, or the held Warning events of a scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventsArgs {
    /// The events of one object.
    Object(ObjectArgs),
    /// The held Warning events of one namespace, or of the whole context.
    Scope {
        /// The namespace, `None` for the whole context.
        namespace: Option<String>,
    },
}

/// `get_pod_logs` arguments, as sent.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawLogsArgs {
    namespace: String,
    pod: String,
    container: Option<String>,
    previous: Option<bool>,
    lines: Option<i64>,
}

/// `get_pod_logs`, checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogsArgs {
    /// The namespace of the Pod.
    pub namespace: String,
    /// The Pod.
    pub pod: String,
    /// The container, `None` for the app's default container.
    pub container: Option<String>,
    /// The run before the last restart.
    pub previous: bool,
    /// The lines to read, 1 to [`MAX_LOG_LINES`].
    pub lines: u16,
}

/// The kinds of `get_why`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhyKind {
    /// A Pod.
    Pod,
    /// An ExternalSecret.
    ExternalSecret,
}

/// `get_why` arguments, as sent.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawWhyArgs {
    kind: String,
    namespace: String,
    name: String,
}

/// `get_why`, checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhyArgs {
    /// Pod or ExternalSecret.
    pub kind: WhyKind,
    /// The namespace.
    pub namespace: String,
    /// The name.
    pub name: String,
}

/// `list_issues` arguments: none.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct IssuesArgs {}

/// `propose_delete` arguments.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProposeDeleteArgs {
    /// A kind, a plural or `plural.group`.
    pub kind: String,
    /// The namespace, `None` for a cluster-scoped kind.
    pub namespace: Option<String>,
    /// The name.
    pub name: String,
    /// One sentence shown to the user.
    pub reason: String,
}

/// `propose_port_forward` arguments, as sent.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawForwardArgs {
    kind: String,
    namespace: String,
    name: String,
    remote_port: i64,
    local_port: Option<i64>,
    reason: String,
}

/// `propose_port_forward`, checked (the kind is checked by the host).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProposePortForwardArgs {
    /// Pod, Service, Deployment or StatefulSet.
    pub kind: String,
    /// The namespace.
    pub namespace: String,
    /// The name.
    pub name: String,
    /// The port of the object.
    pub remote_port: u16,
    /// The port on `127.0.0.1`, 1024 or more.
    pub local_port: Option<u16>,
    /// One sentence shown to the user.
    pub reason: String,
}

/// One call, parsed and checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolArgs {
    /// `list_objects`.
    List(ListArgs),
    /// `get_object`.
    Object(ObjectArgs),
    /// `get_events`.
    Events(EventsArgs),
    /// `get_pod_logs`.
    Logs(LogsArgs),
    /// `get_why`.
    Why(WhyArgs),
    /// `list_issues`.
    Issues,
    /// `propose_delete`.
    ProposeDelete(ProposeDeleteArgs),
    /// `propose_port_forward`.
    ProposePortForward(ProposePortForwardArgs),
}

/// Parses and checks the arguments of the call `name`; `Err` holds the sentence for the
/// model (without `Error: `).
pub fn parse_call(name: &str, arguments: &str) -> Result<ToolArgs, String> {
    let arguments = if arguments.trim().is_empty() {
        "{}"
    } else {
        arguments
    };
    match name {
        "list_objects" => {
            let mut args: ListArgs = read(name, arguments)?;
            check_kind(&args.kind)?;
            args.namespace = optional_name("namespace", args.namespace)?;
            if let Some(text) = &args.name_contains {
                check_free_text("name_contains", text)?;
            }
            Ok(ToolArgs::List(args))
        }
        "get_object" => Ok(ToolArgs::Object(object_args(read(name, arguments)?)?)),
        "get_events" => {
            let raw: RawEventsArgs = read(name, arguments)?;
            let namespace = optional_name("namespace", raw.namespace)?;
            match (raw.kind, raw.name) {
                (Some(kind), Some(object)) => Ok(ToolArgs::Events(EventsArgs::Object(
                    object_args(ObjectArgs {
                        kind,
                        namespace,
                        name: object,
                    })?,
                ))),
                (None, None) => Ok(ToolArgs::Events(EventsArgs::Scope { namespace })),
                _ => Err("give kind and name for the events of one object, or only a namespace, or nothing.".to_string()),
            }
        }
        "get_pod_logs" => {
            let raw: RawLogsArgs = read(name, arguments)?;
            check_name("namespace", &raw.namespace)?;
            check_name("pod", &raw.pod)?;
            let container = optional_name("container", raw.container)?;
            let lines = match raw.lines {
                None => DEFAULT_LOG_LINES,
                Some(lines) => u16::try_from(lines)
                    .ok()
                    .filter(|lines| (1..=MAX_LOG_LINES).contains(lines))
                    .ok_or_else(|| format!("lines must be between 1 and {MAX_LOG_LINES}."))?,
            };
            Ok(ToolArgs::Logs(LogsArgs {
                namespace: raw.namespace,
                pod: raw.pod,
                container,
                previous: raw.previous.unwrap_or(false),
                lines,
            }))
        }
        "get_why" => {
            let raw: RawWhyArgs = read(name, arguments)?;
            let kind = if raw.kind.eq_ignore_ascii_case("Pod") {
                WhyKind::Pod
            } else if raw.kind.eq_ignore_ascii_case("ExternalSecret") {
                WhyKind::ExternalSecret
            } else {
                return Err("get_why works for kind Pod or ExternalSecret only.".to_string());
            };
            check_name("namespace", &raw.namespace)?;
            check_name("name", &raw.name)?;
            Ok(ToolArgs::Why(WhyArgs {
                kind,
                namespace: raw.namespace,
                name: raw.name,
            }))
        }
        "list_issues" => {
            let _: IssuesArgs = read(name, arguments)?;
            Ok(ToolArgs::Issues)
        }
        "propose_delete" => {
            let mut args: ProposeDeleteArgs = read(name, arguments)?;
            check_kind(&args.kind)?;
            args.namespace = optional_name("namespace", args.namespace)?;
            check_name("name", &args.name)?;
            Ok(ToolArgs::ProposeDelete(args))
        }
        "propose_port_forward" => {
            let raw: RawForwardArgs = read(name, arguments)?;
            check_kind(&raw.kind)?;
            check_name("namespace", &raw.namespace)?;
            check_name("name", &raw.name)?;
            let remote_port = u16::try_from(raw.remote_port)
                .ok()
                .filter(|port| *port >= 1)
                .ok_or_else(|| "remote_port must be between 1 and 65535.".to_string())?;
            let local_port = match raw.local_port {
                None => None,
                Some(port) => Some(
                    u16::try_from(port)
                        .ok()
                        .filter(|port| *port >= 1024)
                        .ok_or_else(|| "local_port must be between 1024 and 65535.".to_string())?,
                ),
            };
            Ok(ToolArgs::ProposePortForward(ProposePortForwardArgs {
                kind: raw.kind,
                namespace: raw.namespace,
                name: raw.name,
                remote_port,
                local_port,
                reason: raw.reason,
            }))
        }
        _ => Err(format!(
            "unknown tool {}; the tools are {}.",
            shown(name),
            TOOL_NAMES.join(", ")
        )),
    }
}

/// The arguments of `name`, read with serde.
fn read<T: for<'de> Deserialize<'de>>(name: &str, arguments: &str) -> Result<T, String> {
    serde_json::from_str(arguments)
        .map_err(|error| format!("the arguments of {name} are not valid: {error}."))
}

/// Checks the kind, namespace and name of one object.
fn object_args(mut args: ObjectArgs) -> Result<ObjectArgs, String> {
    check_kind(&args.kind)?;
    args.namespace = optional_name("namespace", args.namespace)?;
    check_name("name", &args.name)?;
    Ok(args)
}

/// An optional name: an empty text counts as absent.
fn optional_name(field: &str, value: Option<String>) -> Result<Option<String>, String> {
    match value {
        Some(text) if text.is_empty() => Ok(None),
        Some(text) => {
            check_name(field, &text)?;
            Ok(Some(text))
        }
        None => Ok(None),
    }
}

/// A Kubernetes name or namespace: 1 to 253 characters, no `/`, no whitespace or control
/// character, not `.` or `..`.
pub fn check_name(field: &str, value: &str) -> Result<(), String> {
    let valid = !value.is_empty()
        && value.chars().count() <= MAX_NAME_CHARS
        && value != "."
        && value != ".."
        && !value
            .chars()
            .any(|c| c == '/' || c.is_whitespace() || c.is_control());
    if valid {
        Ok(())
    } else {
        Err(format!("{field} is not a valid Kubernetes name."))
    }
}

/// A kind, a plural or `plural.group`: 1 to 253 characters, no `/`, no whitespace or
/// control character.
fn check_kind(value: &str) -> Result<(), String> {
    let valid = !value.is_empty()
        && value.chars().count() <= MAX_NAME_CHARS
        && !value
            .chars()
            .any(|c| c == '/' || c.is_whitespace() || c.is_control());
    if valid {
        Ok(())
    } else {
        Err("kind is not a valid Kubernetes kind.".to_string())
    }
}

/// A free text filter: at most 253 characters, no control character.
fn check_free_text(field: &str, value: &str) -> Result<(), String> {
    if value.chars().count() <= MAX_NAME_CHARS && !value.chars().any(char::is_control) {
        Ok(())
    } else {
        Err(format!("{field} is too long or holds control characters."))
    }
}

/// A text of the model made display-safe and short, for a tool line or an error.
pub fn shown(text: &str) -> String {
    cut_chars(&display_safe(text), MAX_NAME_CHARS)
}

/// The tool line of a call that could not be parsed, from what its arguments hold
/// (`None` for an unknown tool and for the proposals, which have no line).
pub fn fallback_read(name: &str, arguments: &str) -> Option<ToolRead> {
    let value: Value = serde_json::from_str(arguments).unwrap_or(Value::Null);
    let text = |field: &str| value.get(field).and_then(Value::as_str).map(shown);
    let required = |field: &str| text(field).unwrap_or_default();
    match name {
        "list_objects" => Some(ToolRead::List {
            kind: required("kind"),
            namespace: text("namespace"),
        }),
        "get_object" => Some(ToolRead::Object {
            kind: required("kind"),
            namespace: text("namespace"),
            name: required("name"),
        }),
        "get_events" => Some(match (text("kind"), text("name")) {
            (None, None) => ToolRead::ScopeEvents {
                namespace: text("namespace"),
            },
            (kind, object) => ToolRead::ObjectEvents {
                kind: kind.unwrap_or_default(),
                namespace: text("namespace"),
                name: object.unwrap_or_default(),
            },
        }),
        "get_pod_logs" => Some(ToolRead::Logs {
            namespace: required("namespace"),
            pod: required("pod"),
            container: required("container"),
            lines: value
                .get("lines")
                .and_then(Value::as_u64)
                .and_then(|lines| u16::try_from(lines).ok())
                .unwrap_or(DEFAULT_LOG_LINES),
            previous: value
                .get("previous")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        }),
        "get_why" => Some(ToolRead::Why {
            kind: required("kind"),
            namespace: required("namespace"),
            name: required("name"),
        }),
        "list_issues" => Some(ToolRead::Issues),
        _ => None,
    }
}

/// `at` as RFC 3339 in UTC, to the second (`2026-12-07T08:41:02Z`); empty when out of
/// range.
pub fn rfc3339(at: UnixMillis) -> String {
    jiff::Timestamp::from_second(at.div_euclid(1_000))
        .map(|timestamp| timestamp.strftime("%Y-%m-%dT%H:%M:%SZ").to_string())
        .unwrap_or_default()
}

/// One event line: `<RFC 3339 UTC> <type> <reason> <kind> <ns/name> x<count>: <message>`.
pub struct EventLine<'a> {
    /// Last (else first) time seen.
    pub at: Option<UnixMillis>,
    /// `Normal`, `Warning` or another type.
    pub event_type: &'a str,
    /// The reason.
    pub reason: &'a str,
    /// The kind of the object.
    pub kind: &'a str,
    /// `namespace/name` (or `name`).
    pub object: &'a str,
    /// The count.
    pub count: u32,
    /// The message.
    pub message: &'a str,
}

impl EventLine<'_> {
    /// The line (the message on one line).
    pub fn text(&self) -> String {
        let at = self.at.map(rfc3339).unwrap_or_else(|| "-".to_string());
        let message = self
            .message
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let reason = if self.reason.is_empty() {
            "-"
        } else {
            self.reason
        };
        format!(
            "{at} {} {reason} {} {} x{}: {message}",
            self.event_type, self.kind, self.object, self.count
        )
    }
}

/// `namespace/name`, or `name` without a namespace.
pub fn object_label(namespace: Option<&str>, name: &str) -> String {
    match namespace {
        Some(namespace) => format!("{namespace}/{name}"),
        None => name.to_string(),
    }
}

/// The first line of a `get_pod_logs` result.
pub fn logs_header(namespace: &str, pod: &str, container: &str, lines: usize) -> String {
    format!("Pod {namespace}/{pod}, container {container}, last {lines} lines:")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calls_are_parsed_and_checked() {
        assert_eq!(tool_schemas().as_array().map(Vec::len), Some(8));
        assert!(ping_schema().is_object());
        assert_eq!(parse_call("list_issues", ""), Ok(ToolArgs::Issues));
        assert_eq!(
            parse_call("get_pod_logs", r#"{"namespace":"payments","pod":"api"}"#),
            Ok(ToolArgs::Logs(LogsArgs {
                namespace: "payments".to_string(),
                pod: "api".to_string(),
                container: None,
                previous: false,
                lines: DEFAULT_LOG_LINES,
            }))
        );
        assert_eq!(
            parse_call("get_events", r#"{"namespace":""}"#),
            Ok(ToolArgs::Events(EventsArgs::Scope { namespace: None }))
        );
        for (name, arguments) in [
            ("get_object", r#"{"kind":"Pod","name":"../etc"}"#),
            ("get_object", r#"{"kind":"Pod","name":"a b"}"#),
            ("get_object", r#"{"kind":"Pod","name":".."}"#),
            (
                "get_object",
                r#"{"kind":"Pod","name":"api","verb":"delete"}"#,
            ),
            (
                "get_pod_logs",
                r#"{"namespace":"payments","pod":"api","lines":500}"#,
            ),
            ("get_events", r#"{"kind":"Pod"}"#),
            (
                "get_why",
                r#"{"kind":"Deployment","namespace":"a","name":"b"}"#,
            ),
            (
                "propose_port_forward",
                r#"{"kind":"Pod","namespace":"a","name":"b","remote_port":80,"local_port":80,"reason":"x"}"#,
            ),
            ("delete_object", "{}"),
            ("list_objects", "not json"),
        ] {
            assert!(parse_call(name, arguments).is_err(), "{name} {arguments}");
        }
        assert_eq!(fallback_read("delete_object", "{}"), None);
        assert_eq!(
            fallback_read("get_object", r#"{"kind":"Pod","name":"a b"}"#),
            Some(ToolRead::Object {
                kind: "Pod".to_string(),
                namespace: None,
                name: "a b".to_string(),
            })
        );
        assert_eq!(rfc3339(1_765_096_862_118), "2025-12-07T08:41:02Z");
    }
}
