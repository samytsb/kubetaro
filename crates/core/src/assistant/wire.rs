//! The messages of a conversation, the request bodies, the error bodies and the mapping
//! of HTTP statuses to `assistant.*` codes.
//!
//! A chat request body has exactly four keys: `model`, `messages`, `tools`, `stream`
//! (no `temperature`, `max_tokens`, `tool_choice` or `stream_options`). The user text and
//! the tool results enter it only as [`Sealed`]; the reasoning of the model is never kept,
//! so it is never sent back.

use kd_api::Code;
use kd_api::codes::param;
use kd_api::text::display_safe;
use serde_json::{Value, json};

use super::redact::{Sealed, redact};
use super::sse::StreamAssembler;
use super::tools::{ping_schema, tool_schemas};
use super::{AssistantFailure, Caps, cut_chars};

/// What closes an exchange whose round in flight was dropped without any text shown.
pub const STOPPED_BEFORE_ANSWERING: &str = "[stopped before answering]";

/// One tool call asked by the model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolCall {
    /// `id` (or `call_<round>_<index>` when the server gave none).
    pub id: String,
    /// `function.name`.
    pub name: String,
    /// `function.arguments`, a JSON text (`{}` when empty).
    pub arguments: String,
}

impl ToolCall {
    /// Whether its arguments are longer than [`Caps::ARGUMENT_BYTES`]: the call is not
    /// run.
    pub fn too_long(&self) -> bool {
        self.arguments.len() > Caps::ARGUMENT_BYTES
    }
}

/// The calls of a round as the history keeps them: a call that is not run (past
/// [`Caps::CALLS_PER_ROUND`], or [`ToolCall::too_long`]) keeps its id and name with `{}`
/// as its arguments, so that what the model wrote is not sent back with every request.
/// Every call still gets its tool message, so the history stays valid.
pub fn kept_calls(calls: &[ToolCall]) -> Vec<ToolCall> {
    calls
        .iter()
        .enumerate()
        .map(|(index, call)| ToolCall {
            id: call.id.clone(),
            name: call.name.clone(),
            arguments: if index >= Caps::CALLS_PER_ROUND || call.too_long() {
                "{}".to_string()
            } else {
                call.arguments.clone()
            },
        })
        .collect()
}

/// How a round ended, as read from the answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnswerEnd {
    /// The model asked for the tool calls of [`Assembled::calls`].
    Tools,
    /// The answer is complete.
    Done,
    /// The answer stopped early (`length`, or a stream without `[DONE]` nor finish).
    Cut,
    /// The answer was refused (`content_filter`).
    Failed(AssistantFailure),
}

/// One round as the server answered it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assembled {
    /// The text of the round (no reasoning).
    pub text: String,
    /// The tool calls, in index order.
    pub calls: Vec<ToolCall>,
    /// How it ended.
    pub end: AnswerEnd,
}

/// One message of the conversation sent with each request (the system prompt apart).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WireMessage {
    /// The question of the user.
    User(Sealed),
    /// A final answer (or the text shown before a stop, a cut or a failure).
    AssistantText(String),
    /// A round that asked for tools, with the text it carried.
    AssistantCalls {
        /// The text of the round, if any (`content: null` otherwise).
        text: Option<String>,
        /// The calls.
        calls: Vec<ToolCall>,
    },
    /// The result of one call.
    Tool {
        /// [`ToolCall::id`].
        call_id: String,
        /// The sealed result.
        content: Sealed,
    },
}

impl WireMessage {
    /// The JSON form of the message.
    fn to_json(&self) -> Value {
        match self {
            WireMessage::User(content) => json!({"role": "user", "content": content.text()}),
            WireMessage::AssistantText(text) => json!({"role": "assistant", "content": text}),
            WireMessage::AssistantCalls { text, calls } => {
                let calls: Vec<Value> = calls
                    .iter()
                    .map(|call| {
                        json!({
                            "id": call.id,
                            "type": "function",
                            "function": {"name": call.name, "arguments": call.arguments},
                        })
                    })
                    .collect();
                json!({"role": "assistant", "content": text, "tool_calls": calls})
            }
            WireMessage::Tool { call_id, content } => {
                json!({"role": "tool", "tool_call_id": call_id, "content": content.text()})
            }
        }
    }
}

/// The conversation of one context: whole exchanges (a question up to the next one).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct History {
    messages: Vec<WireMessage>,
}

impl History {
    /// An empty conversation.
    pub fn new() -> Self {
        History::default()
    }

    /// The messages, oldest first.
    pub fn messages(&self) -> &[WireMessage] {
        &self.messages
    }

    /// The number of messages.
    pub fn len(&self) -> usize {
        self.messages.len()
    }

    /// Whether the conversation is empty.
    pub fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }

    /// Appends a message.
    pub fn push(&mut self, message: WireMessage) {
        self.messages.push(message);
    }

    /// Forgets everything.
    pub fn clear(&mut self) {
        self.messages.clear();
    }

    /// Keeps the first `len` messages (drops a round in flight).
    pub fn truncate(&mut self, len: usize) {
        self.messages.truncate(len);
    }

    /// Drops the oldest whole exchanges until the JSON of the messages fits in
    /// `max_bytes`; the last exchange (the current question) always stays. Each message
    /// is measured once.
    pub fn trim(&mut self, max_bytes: usize) {
        let sizes: Vec<usize> = self
            .messages
            .iter()
            .map(|message| message.to_json().to_string().len() + 1)
            .collect();
        let mut size: usize = sizes.iter().sum();
        let mut start = 0;
        while size > max_bytes {
            let next_exchange = self
                .messages
                .iter()
                .enumerate()
                .skip(start + 1)
                .find(|(_, message)| matches!(message, WireMessage::User(_)))
                .map(|(index, _)| index);
            let Some(index) = next_exchange else {
                break;
            };
            size -= sizes[start..index].iter().sum::<usize>();
            start = index;
        }
        self.messages.drain(..start);
    }
}

/// The body of one streamed round.
pub fn chat_body(model: &str, system: &str, messages: &[WireMessage]) -> Vec<u8> {
    let mut all = Vec::with_capacity(messages.len() + 1);
    all.push(json!({"role": "system", "content": system}));
    all.extend(messages.iter().map(WireMessage::to_json));
    let body = json!({
        "model": model,
        "messages": all,
        "tools": tool_schemas(),
        "stream": true,
    });
    body.to_string().into_bytes()
}

/// The body of the "Save and test" request: one tiny non-streamed question with one
/// tool, so that a server that refuses tools fails the test.
pub fn test_body(model: &str) -> Vec<u8> {
    let body = json!({
        "model": model,
        "messages": [{"role": "user", "content": "Reply with OK."}],
        "tools": [ping_schema()],
        "max_tokens": 16,
        "stream": false,
    });
    body.to_string().into_bytes()
}

/// `bad_answer`: what the server sent cannot be read.
fn bad_answer() -> AssistantFailure {
    AssistantFailure::new(Code::AssistantBadAnswer)
}

/// A JSON answer (non-streamed): `choices[0].message.{content, tool_calls}` and
/// `choices[0].finish_reason`, the same outcome as a stream.
pub fn parse_json_answer(body: &[u8], round: u8) -> Result<Assembled, AssistantFailure> {
    let value: Value = serde_json::from_slice(body).map_err(|_| bad_answer())?;
    if let Some(error) = value.get("error").filter(|error| !error.is_null()) {
        return Err(failure_for_stream_error(error));
    }
    let has_choice = value
        .get("choices")
        .and_then(Value::as_array)
        .is_some_and(|choices| !choices.is_empty());
    if !has_choice {
        return Err(bad_answer());
    }
    let mut assembler = StreamAssembler::new();
    assembler.feed_value(&value, "message")?;
    assembler.mark_done();
    Ok(assembler.finish(round))
}

/// Whether the answer to the test request is a success: any JSON with `choices`.
pub fn check_test_answer(body: &[u8]) -> Result<(), AssistantFailure> {
    let value: Value = serde_json::from_slice(body).map_err(|_| bad_answer())?;
    if let Some(error) = value.get("error").filter(|error| !error.is_null()) {
        return Err(failure_for_stream_error(error));
    }
    if value.get("choices").is_some() {
        Ok(())
    } else {
        Err(bad_answer())
    }
}

/// The `message` parameter, cleaned for display.
pub(crate) fn message_param(text: &str) -> (&'static str, String) {
    (param::MESSAGE, clean_message(text))
}

/// A message of the server made safe to show and to log: display-safe, redacted, on one
/// line, at most [`Caps::MESSAGE_CHARS`] characters.
pub fn clean_message(text: &str) -> String {
    let safe = display_safe(text);
    let redacted = redact(&safe).text;
    let one_line = redacted.split_whitespace().collect::<Vec<_>>().join(" ");
    cut_chars(&one_line, Caps::MESSAGE_CHARS)
}

/// The message of an error body: `{"error":{"message"}}`, else `{"error":"…"}`, else
/// `{"detail"}`, else `{"message"}`, cleaned ([`clean_message`]). `None` when the body is
/// not JSON or holds none of them.
pub fn error_message(body: &[u8]) -> Option<String> {
    let value: Value = serde_json::from_slice(body).ok()?;
    let text = value
        .pointer("/error/message")
        .and_then(Value::as_str)
        .or_else(|| value.get("error").and_then(Value::as_str))
        .or_else(|| value.get("detail").and_then(Value::as_str))
        .or_else(|| value.get("message").and_then(Value::as_str))?;
    let cleaned = clean_message(text);
    (!cleaned.is_empty()).then_some(cleaned)
}

/// Whether a message of the server is about tools (or function calling).
fn mentions_tools(message: &str) -> bool {
    let lower = message.to_lowercase();
    lower.contains("tool") || lower.contains("function")
}

/// The failure of a non-2xx answer. `server` is `scheme://authority` of the base URL.
pub fn failure_for_status(status: u16, message: Option<String>, server: &str) -> AssistantFailure {
    let mut params: Vec<(&str, String)> = Vec::new();
    let with_message = |params: &mut Vec<(&str, String)>| {
        if let Some(message) = &message {
            params.push((param::MESSAGE, message.clone()));
        }
    };
    let code = match status {
        400 if message.as_deref().is_some_and(mentions_tools) => {
            with_message(&mut params);
            Code::AssistantToolsRefused
        }
        401 => Code::AssistantUnauthorized,
        403 => {
            with_message(&mut params);
            Code::AssistantForbidden
        }
        404 => {
            params.push((param::SERVER, server.to_string()));
            Code::AssistantNotFound
        }
        408 => Code::AssistantTimeout,
        429 => Code::AssistantRateLimited,
        500..=599 => {
            params.push((param::STATUS, status.to_string()));
            with_message(&mut params);
            Code::AssistantServerError
        }
        _ => {
            params.push((param::STATUS, status.to_string()));
            with_message(&mut params);
            Code::AssistantRejected
        }
    };
    AssistantFailure::with(code, &params)
}

/// The failure of a payload with a top-level `error` (stream or JSON answer):
/// `tools_refused` when its message is about tools, else `server_error` (MESSAGE only).
pub(crate) fn failure_for_stream_error(error: &Value) -> AssistantFailure {
    let text = error
        .get("message")
        .and_then(Value::as_str)
        .or_else(|| error.as_str())
        .map(clean_message)
        .filter(|message| !message.is_empty());
    let code = if text.as_deref().is_some_and(mentions_tools) {
        Code::AssistantToolsRefused
    } else {
        Code::AssistantServerError
    };
    match text {
        Some(message) => AssistantFailure::with(code, &[(param::MESSAGE, message)]),
        None => AssistantFailure::new(code),
    }
}

#[cfg(test)]
mod tests {
    use kd_api::Kind;

    use super::*;
    use crate::assistant::redact::{ResultCap, seal, seal_question};
    use crate::assistant::tools::TOOL_NAMES;

    const SECRET_WITNESS: &str = "kd-witness-secret-value";

    #[test]
    fn the_request_holds_only_model_messages_tools_and_stream() {
        // The tool call comes through the assembler, which saw a reasoning delta.
        let mut assembler = StreamAssembler::new();
        for payload in [
            r#"{"choices":[{"delta":{"reasoning_content":"kd-witness-reasoning"}}]}"#,
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_0","function":{"name":"get_object","arguments":"{\"kind\":\"Secret\",\"namespace\":\"payments\",\"name\":\"db\"}"}}]},"finish_reason":"tool_calls"}]}"#,
            "[DONE]",
        ] {
            assert!(assembler.feed(payload).is_ok());
        }
        let assembled = assembler.finish(0);
        assert_eq!(assembled.end, AnswerEnd::Tools);

        let encoded = "a2Qtd2l0bmVzcy1zZWNyZXQtdmFsdWU=";
        let secret = json!({
            "apiVersion": "v1",
            "kind": "Secret",
            "metadata": {
                "name": "db",
                "namespace": "payments",
                "annotations": {
                    "kubectl.kubernetes.io/last-applied-configuration":
                        format!("{{\"stringData\":{{\"password\":\"{SECRET_WITNESS}\"}}}}"),
                },
            },
            "data": {"password": encoded},
            "stringData": {"password": SECRET_WITNESS},
            "type": "Opaque",
        });
        let yaml = crate::yaml::object_yaml(Kind::Secret, &secret);
        let result = seal(yaml.as_str(), ResultCap::KeepStart);
        assert!(!result.text().contains(SECRET_WITNESS), "{}", result.text());
        assert!(!result.text().contains(encoded), "{}", result.text());

        let mut history = History::new();
        history.push(WireMessage::User(seal_question(
            "Pourquoi payments/api redémarre ?",
        )));
        history.push(WireMessage::AssistantCalls {
            text: None,
            calls: assembled.calls,
        });
        history.push(WireMessage::Tool {
            call_id: "call_0".to_string(),
            content: result,
        });
        history.push(WireMessage::AssistantText(
            "The Secret db exists.".to_string(),
        ));
        let body = chat_body(
            "fake-model",
            "You are the cluster assistant.",
            history.messages(),
        );
        let text = String::from_utf8(body.clone()).unwrap_or_default();
        assert!(!text.contains("reasoning"), "{text}");
        assert!(
            !text.contains(SECRET_WITNESS) && !text.contains(encoded),
            "{text}"
        );

        let value: Value = serde_json::from_slice(&body).unwrap_or_default();
        let keys: Vec<&str> = value
            .as_object()
            .map(|object| object.keys().map(String::as_str).collect())
            .unwrap_or_default();
        assert_eq!(keys, ["messages", "model", "stream", "tools"]);
        assert_eq!(value["stream"], json!(true));
        assert_eq!(value["model"], json!("fake-model"));
        let tools = value["tools"].as_array().cloned().unwrap_or_default();
        let names: Vec<&str> = tools
            .iter()
            .filter_map(|tool| tool["function"]["name"].as_str())
            .collect();
        assert_eq!(names, TOOL_NAMES);
        for tool in &tools {
            assert_eq!(tool["type"], json!("function"));
            assert_eq!(tool["function"]["parameters"]["type"], json!("object"));
            assert_eq!(
                tool["function"]["parameters"]["additionalProperties"],
                json!(false)
            );
        }
        let messages = value["messages"].as_array().cloned().unwrap_or_default();
        let roles: Vec<&str> = messages
            .iter()
            .filter_map(|message| message["role"].as_str())
            .collect();
        assert_eq!(roles, ["system", "user", "assistant", "tool", "assistant"]);
        assert_eq!(messages[2]["content"], Value::Null);
        assert!(
            messages[2]
                .as_object()
                .is_some_and(|object| object.contains_key("content"))
        );
        assert_eq!(messages[2]["tool_calls"][0]["id"], json!("call_0"));
        assert_eq!(messages[2]["tool_calls"][0]["type"], json!("function"));
        assert_eq!(messages[3]["tool_call_id"], json!("call_0"));
        assert!(
            messages[3]["content"]
                .as_str()
                .is_some_and(|content| content.contains("name: db")),
            "{}",
            messages[3]
        );
    }

    #[test]
    fn statuses_and_error_bodies_map_to_codes() {
        let message =
            error_message(br#"{"error":{"message":"model does not support tools\nat all"}}"#);
        assert_eq!(
            message.as_deref(),
            Some("model does not support tools at all")
        );
        assert_eq!(
            failure_for_status(400, message, "https://llm.example").code,
            Code::AssistantToolsRefused
        );
        assert_eq!(
            error_message(br#"{"detail":"Not Found"}"#).as_deref(),
            Some("Not Found")
        );
        assert_eq!(error_message(b"<html>bad gateway</html>"), None);
        let leaked =
            error_message(br#"{"error":"invalid key sk-proj-abcdefghij0123456789abcdefghij0123"}"#);
        assert!(
            leaked
                .as_deref()
                .is_some_and(|text| !text.contains("abcdefghij0123")),
            "{leaked:?}"
        );
        // A LiteLLM error that echoes the virtual key never shows it.
        let echoed = error_message(
            br#"{"error":{"message":"Authentication Error, invalid proxy key=sk-Zx81kQ_3vLmP0aB7cD9eFg"}}"#, // gitleaks:allow (fake test value)
        );
        assert!(
            echoed
                .as_deref()
                .is_some_and(|text| !text.contains("Zx81kQ_3vLmP0aB7cD9eFg")),
            "{echoed:?}"
        );
        assert_eq!(
            failure_for_status(401, None, "").code,
            Code::AssistantUnauthorized
        );
        let not_found = failure_for_status(404, None, "https://llm.example");
        assert_eq!(not_found.code, Code::AssistantNotFound);
        assert_eq!(
            not_found.params.get(param::SERVER).map(String::as_str),
            Some("https://llm.example")
        );
        assert_eq!(
            failure_for_status(429, None, "").code,
            Code::AssistantRateLimited
        );
        assert_eq!(
            failure_for_status(422, None, "").code,
            Code::AssistantRejected
        );
        assert_eq!(
            failure_for_status(503, None, "").code,
            Code::AssistantServerError
        );
    }

    #[test]
    fn old_exchanges_are_dropped_first() {
        let mut history = History::new();
        for index in 0..3 {
            history.push(WireMessage::User(seal_question(&format!(
                "question {index}"
            ))));
            history.push(WireMessage::AssistantText("x".repeat(400)));
        }
        history.trim(1_000);
        assert_eq!(history.len(), 4);
        assert_eq!(
            history.messages()[0],
            WireMessage::User(seal_question("question 1"))
        );
        history.trim(10);
        assert_eq!(history.len(), 2, "the current exchange always stays");

        // A call that is not run (too long, or past the calls of a round) is kept as `{}`.
        let calls: Vec<ToolCall> = (0..=Caps::CALLS_PER_ROUND)
            .map(|index| ToolCall {
                id: format!("call_{index}"),
                name: "list_issues".to_string(),
                arguments: if index == 1 {
                    format!("{{\"x\":\"{}\"}}", "z".repeat(Caps::ARGUMENT_BYTES))
                } else {
                    "{\"a\":1}".to_string()
                },
            })
            .collect();
        let kept = kept_calls(&calls);
        let arguments: Vec<&str> = kept.iter().map(|call| call.arguments.as_str()).collect();
        assert_eq!(
            arguments,
            [
                "{\"a\":1}",
                "{}",
                "{\"a\":1}",
                "{\"a\":1}",
                "{\"a\":1}",
                "{\"a\":1}",
                "{}"
            ]
        );
        assert!(
            kept.iter()
                .zip(&calls)
                .all(|(kept, call)| kept.id == call.id)
        );
    }
}
