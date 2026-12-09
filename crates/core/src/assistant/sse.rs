//! Server-sent events of a streamed chat completion, parsed by hand.
//!
//! [`SseDecoder`] turns raw body chunks into `data` payloads. It works on bytes, so a
//! chunk may end in the middle of a line or of a UTF-8 character, and a blank line ends an
//! event (which is why it does not use `BodyStream::next_line`: that one skips blank
//! lines). [`StreamAssembler`] turns the payloads into text deltas, tool calls and the
//! finish of the round.

use std::collections::BTreeMap;

use kd_api::Code;
use serde_json::Value;

use super::wire::{AnswerEnd, Assembled, ToolCall, failure_for_stream_error, message_param};
use super::{AssistantFailure, Caps};

/// The most tool calls one answer may carry.
const MAX_CALLS: usize = 64;

/// `bad_answer`: what the server sent cannot be read.
fn bad_answer() -> AssistantFailure {
    AssistantFailure::new(Code::AssistantBadAnswer)
}

/// Bytes → `data` payloads.
#[derive(Debug, Default)]
pub struct SseDecoder {
    /// Bytes of the line being read.
    line: Vec<u8>,
    /// The `data` lines of the event being read, joined with `\n`.
    data: Option<Vec<u8>>,
}

impl SseDecoder {
    /// A decoder at the start of a stream.
    pub fn new() -> Self {
        SseDecoder::default()
    }

    /// Reads one chunk; returns the payloads of the events it completed, in order.
    pub fn push(&mut self, chunk: &[u8]) -> Result<Vec<String>, AssistantFailure> {
        let mut payloads = Vec::new();
        let mut rest = chunk;
        while let Some(position) = rest.iter().position(|byte| *byte == b'\n') {
            self.line.extend_from_slice(&rest[..position]);
            rest = &rest[position + 1..];
            let line = std::mem::take(&mut self.line);
            if let Some(payload) = self.line_done(&line)? {
                payloads.push(payload);
            }
        }
        self.line.extend_from_slice(rest);
        if self.line.len() > Caps::ANSWER_BODY_BYTES {
            return Err(bad_answer());
        }
        Ok(payloads)
    }

    /// The end of the stream: the payload of a last event without its blank line.
    pub fn finish(&mut self) -> Result<Option<String>, AssistantFailure> {
        let line = std::mem::take(&mut self.line);
        if let Some(payload) = self.line_done(&line)? {
            return Ok(Some(payload));
        }
        self.dispatch()
    }

    /// One complete line, without its `\n`.
    fn line_done(&mut self, line: &[u8]) -> Result<Option<String>, AssistantFailure> {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.is_empty() {
            return self.dispatch();
        }
        if line.starts_with(b":") {
            // A comment (`: keep-alive`).
            return Ok(None);
        }
        let (field, value) = match line.iter().position(|byte| *byte == b':') {
            Some(colon) => {
                let value = &line[colon + 1..];
                (&line[..colon], value.strip_prefix(b" ").unwrap_or(value))
            }
            None => (line, &b""[..]),
        };
        // `event`, `id`, `retry` and unknown fields are ignored.
        if field == b"data" {
            match &mut self.data {
                Some(data) => {
                    data.push(b'\n');
                    data.extend_from_slice(value);
                }
                None => self.data = Some(value.to_vec()),
            }
            if self
                .data
                .as_ref()
                .is_some_and(|data| data.len() > Caps::ANSWER_BODY_BYTES)
            {
                return Err(bad_answer());
            }
        }
        Ok(None)
    }

    /// The end of an event: its payload, if it had `data` lines.
    fn dispatch(&mut self) -> Result<Option<String>, AssistantFailure> {
        match self.data.take() {
            Some(data) => String::from_utf8(data).map(Some).map_err(|_| bad_answer()),
            None => Ok(None),
        }
    }
}

/// One tool call being assembled.
#[derive(Debug, Default)]
struct PartialCall {
    id: Option<String>,
    name: Option<String>,
    arguments: String,
}

/// Payloads → text deltas, tool calls and the finish (`choices[0]` only).
///
/// `reasoning_content` and `reasoning` are dropped: never shown, kept or sent back.
#[derive(Debug, Default)]
pub struct StreamAssembler {
    text: String,
    calls: BTreeMap<u64, PartialCall>,
    finish: Option<String>,
    done: bool,
}

impl StreamAssembler {
    /// An assembler at the start of a round.
    pub fn new() -> Self {
        StreamAssembler::default()
    }

    /// Reads one payload; returns the text it appends (empty when none). `[DONE]` ends
    /// the round ([`StreamAssembler::is_done`]); a payload with a top-level `error` ends
    /// the turn (`Err`).
    pub fn feed(&mut self, payload: &str) -> Result<String, AssistantFailure> {
        if payload.trim() == "[DONE]" {
            self.done = true;
            return Ok(String::new());
        }
        let value: Value = serde_json::from_str(payload).map_err(|_| bad_answer())?;
        self.feed_value(&value, "delta")
    }

    /// Reads one decoded chunk whose `choices[0].<part>` holds the content and the calls
    /// (`delta` in a stream, `message` in a JSON answer).
    pub(super) fn feed_value(
        &mut self,
        value: &Value,
        part: &str,
    ) -> Result<String, AssistantFailure> {
        if let Some(error) = value.get("error").filter(|error| !error.is_null()) {
            return Err(failure_for_stream_error(error));
        }
        let Some(choice) = value
            .get("choices")
            .and_then(Value::as_array)
            .and_then(|choices| choices.first())
        else {
            // A usage payload (empty `choices`).
            return Ok(String::new());
        };
        let mut appended = String::new();
        if let Some(delta) = choice.get(part) {
            if let Some(content) = delta.get("content").and_then(Value::as_str) {
                self.text.push_str(content);
                appended.push_str(content);
            }
            if let Some(items) = delta.get("tool_calls").and_then(Value::as_array) {
                for (position, item) in items.iter().enumerate() {
                    self.add_call_piece(item, position)?;
                }
            }
        }
        if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
            self.finish = Some(reason.to_string());
        }
        Ok(appended)
    }

    /// One `tool_calls[]` item: `index` (else its position) selects the call; `id` and
    /// `function.name` come from the first item that has them; `function.arguments`
    /// pieces are joined.
    fn add_call_piece(&mut self, item: &Value, position: usize) -> Result<(), AssistantFailure> {
        let index = item
            .get("index")
            .and_then(Value::as_u64)
            .unwrap_or(u64::try_from(position).unwrap_or(u64::MAX));
        if !self.calls.contains_key(&index) && self.calls.len() >= MAX_CALLS {
            return Err(bad_answer());
        }
        let call = self.calls.entry(index).or_default();
        let text_of = |value: Option<&Value>| {
            value
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
                .map(str::to_string)
        };
        if call.id.is_none() {
            call.id = text_of(item.get("id"));
        }
        if let Some(function) = item.get("function") {
            if call.name.is_none() {
                call.name = text_of(function.get("name"));
            }
            if let Some(piece) = function.get("arguments").and_then(Value::as_str) {
                call.arguments.push_str(piece);
                if call.arguments.len() > Caps::ANSWER_BODY_BYTES {
                    return Err(bad_answer());
                }
            }
        }
        Ok(())
    }

    /// Marks the round as complete (a JSON answer has no `[DONE]`).
    pub(super) fn mark_done(&mut self) {
        self.done = true;
    }

    /// Whether `[DONE]` was read.
    pub fn is_done(&self) -> bool {
        self.done
    }

    /// The text of the round so far.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The round as it ended. A call without an `id` gets `call_<round>_<index>`; empty
    /// arguments are `{}`.
    pub fn finish(self, round: u8) -> Assembled {
        let calls: Vec<ToolCall> = self
            .calls
            .into_iter()
            .map(|(index, call)| ToolCall {
                id: call.id.unwrap_or_else(|| format!("call_{round}_{index}")),
                name: call.name.unwrap_or_default(),
                arguments: if call.arguments.trim().is_empty() {
                    "{}".to_string()
                } else {
                    call.arguments
                },
            })
            .collect();
        let end = match self.finish.as_deref() {
            None if !self.done => AnswerEnd::Cut,
            _ if !calls.is_empty() => AnswerEnd::Tools,
            Some("length") => AnswerEnd::Cut,
            Some("content_filter") => AnswerEnd::Failed(AssistantFailure::with(
                Code::AssistantRejected,
                &[message_param("content filter")],
            )),
            _ => AnswerEnd::Done,
        };
        Assembled {
            text: self.text,
            calls,
            end,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assistant::wire::parse_json_answer;

    /// Feeds `chunks` through a decoder and an assembler; returns the deltas and the end.
    fn run(chunks: &[&[u8]]) -> (Vec<String>, Result<Assembled, AssistantFailure>) {
        let mut decoder = SseDecoder::new();
        let mut assembler = StreamAssembler::new();
        let mut deltas = Vec::new();
        let mut feed =
            |payload: String, deltas: &mut Vec<String>| -> Result<(), AssistantFailure> {
                let delta = assembler.feed(&payload)?;
                if !delta.is_empty() {
                    deltas.push(delta);
                }
                Ok(())
            };
        for chunk in chunks {
            match decoder.push(chunk) {
                Ok(payloads) => {
                    for payload in payloads {
                        if let Err(failure) = feed(payload, &mut deltas) {
                            return (deltas, Err(failure));
                        }
                    }
                }
                Err(failure) => return (deltas, Err(failure)),
            }
        }
        match decoder.finish() {
            Ok(Some(payload)) => {
                if let Err(failure) = feed(payload, &mut deltas) {
                    return (deltas, Err(failure));
                }
            }
            Ok(None) => {}
            Err(failure) => return (deltas, Err(failure)),
        }
        (deltas, Ok(assembler.finish(1)))
    }

    #[test]
    fn deltas_are_assembled_across_chunks() {
        let stream = concat!(
            ": keep-alive\n\n",
            "data: {\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"Le Pod \"}}]}\n\n",
            "data: {\"choices\":[{\"index\":0,\"delta\":{\"reasoning_content\":\"kd-witness-reasoning\"}}]}\n\n",
            "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"redémarre\"}}]}\r\n\r\n",
            "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_a\",\"type\":\"function\",\"function\":{\"name\":\"get_why\",\"arguments\":\"{\\\"kind\\\":\\\"Pod\\\",\"}}]}}]}\n\n",
            "event: message\n",
            "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":1,\"id\":\"call_b\",\"function\":{\"name\":\"list_issues\",\"arguments\":\"\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"\\\"namespace\\\":\\\"payments\\\",\\\"name\\\":\\\"api\\\"}\"}}]}}]}\n\n",
            "data: {\"choices\":[],\"usage\":{\"total_tokens\":12}}\n\n",
            "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
            "data: [DONE]\n\n",
        )
        .as_bytes();
        // Split mid-line and inside "é" (two bytes in UTF-8).
        let accent = stream
            .windows(2)
            .position(|pair| pair == "é".as_bytes())
            .unwrap_or(0);
        let cuts = [5, 40, accent + 1, accent + 30, stream.len() - 9];
        let mut chunks: Vec<&[u8]> = Vec::new();
        let mut start = 0;
        for cut in cuts {
            chunks.push(&stream[start..cut]);
            start = cut;
        }
        chunks.push(&stream[start..]);
        let (deltas, assembled) = run(&chunks);
        assert_eq!(deltas, ["Le Pod ", "redémarre"]);
        let assembled = assembled.expect("assembled");
        assert_eq!(assembled.text, "Le Pod redémarre");
        assert_eq!(assembled.end, AnswerEnd::Tools);
        assert_eq!(
            assembled.calls,
            [
                ToolCall {
                    id: "call_a".to_string(),
                    name: "get_why".to_string(),
                    arguments: r#"{"kind":"Pod","namespace":"payments","name":"api"}"#.to_string(),
                },
                ToolCall {
                    id: "call_b".to_string(),
                    name: "list_issues".to_string(),
                    arguments: "{}".to_string(),
                },
            ]
        );
        assert!(!format!("{assembled:?}").contains("kd-witness-reasoning"));

        // The same answer as one JSON body.
        let json = r#"{"choices":[{"index":0,"message":{"role":"assistant","content":"Le Pod redémarre","reasoning_content":"kd-witness-reasoning","tool_calls":[{"id":"call_a","type":"function","function":{"name":"get_why","arguments":"{\"kind\":\"Pod\",\"namespace\":\"payments\",\"name\":\"api\"}"}},{"id":"call_b","type":"function","function":{"name":"list_issues","arguments":""}}]},"finish_reason":"tool_calls"}]}"#;
        assert_eq!(parse_json_answer(json.as_bytes(), 1), Ok(assembled));

        // An error payload ends the turn.
        let (_, refused) =
            run(&[b"data: {\"error\":{\"message\":\"tools are not supported\"}}\n\n"]);
        assert_eq!(
            refused,
            Err(AssistantFailure::with(
                Code::AssistantToolsRefused,
                &[message_param("tools are not supported")]
            ))
        );

        // A stream that stops without `[DONE]` nor a finish reason keeps its text: Cut.
        let (_, cut) =
            run(&[b"data: {\"choices\":[{\"delta\":{\"content\":\"Le d\"}}]}\n\ndata: {\"choi"]);
        let cut = cut.map(|assembled| (assembled.text, assembled.end));
        assert_eq!(
            cut,
            Err(bad_answer()),
            "a half payload at the end is unreadable"
        );
        let (_, cut) = run(&[b"data: {\"choices\":[{\"delta\":{\"content\":\"Le d\"}}]}\n\n"]);
        let cut = cut.map(|assembled| (assembled.text, assembled.end));
        assert_eq!(cut, Ok(("Le d".to_string(), AnswerEnd::Cut)));
    }
}
