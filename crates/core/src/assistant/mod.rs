//! The cluster assistant: the OpenAI-compatible client, its SSE decoder, its tools and the
//! redaction every text goes through before it leaves the app.
//!
//! - [`mod@redact`]: [`redact::redact`], the one redaction function, and [`redact::Sealed`], a
//!   tool content only [`redact::seal`] can build;
//! - [`wire`]: the messages of the conversation ([`wire::WireMessage`]), the request
//!   bodies, the error bodies and the HTTP status mapping;
//! - [`sse`]: [`sse::SseDecoder`] (bytes → `data` payloads) and [`sse::StreamAssembler`]
//!   (payloads → text deltas, tool calls, finish);
//! - [`tools`]: the 8 tool schemas, the argument parsing and checks, the result texts;
//! - [`prompt`]: the system prompt;
//! - [`client`]: [`client::LlmClient`] (one streamed round, the test request) and the
//!   transports to the assistant server.
//!
//! The assistant reads and proposes, never acts: no tool writes, switches context or reads
//! the data of a Secret. kd-shell runs the loop (`assistant_host` on the engine thread,
//! `live_runtime::assistant_io` on the io runtime).

pub mod client;
pub mod prompt;
pub mod redact;
pub mod sse;
pub mod tools;
pub mod wire;

use std::time::Duration;

use kd_api::codes::{Code, Params};

pub use self::client::{Endpoint, LlmClient, RoundOutcome, RoundReport};
pub use self::prompt::{PromptFacts, system_prompt};
pub use self::redact::{
    Redacted, ResultCap, Sealed, hide_typed_values, redact, seal, seal_at_most, seal_question,
};
pub use self::wire::{History, ToolCall, WireMessage, kept_calls};

/// The caps of the assistant (section "Caps" of the design).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Caps;

impl Caps {
    /// Tool rounds per question.
    pub const TOOL_ROUNDS: u8 = 8;
    /// Requests per question: the tool rounds and the answer.
    pub const REQUESTS: usize = 9;
    /// Calls run per round; the others get an error result.
    pub const CALLS_PER_ROUND: usize = 6;
    /// Characters of one tool result.
    pub const RESULT_CHARS: usize = 16_000;
    /// Tool characters per question: a read gets at most what is left of them.
    pub const QUESTION_TOOL_CHARS: usize = 96_000;
    /// Characters a read needs left of [`Caps::QUESTION_TOOL_CHARS`] to run; with fewer
    /// it is refused (the reading budget is used).
    pub const MIN_RESULT_ROOM: usize = 256;
    /// Bytes of JSON of the history (system prompt excluded).
    pub const HISTORY_BYTES: usize = 160 * 1024;
    /// Bytes of answer text per round (a JSON answer too); past it the round ends cut.
    pub const ANSWER_BYTES: usize = 64 * 1024;
    /// Bytes of the arguments of one tool call: a longer call is not run, and the
    /// history keeps `{}` for it.
    pub const ARGUMENT_BYTES: usize = 16 * 1024;
    /// Bytes of one request body: a larger one is not sent, and the turn ends cut.
    pub const REQUEST_BYTES: usize = 1024 * 1024;
    /// One question, from the ask to the last event.
    pub const TURN: Duration = Duration::from_secs(300);
    /// Silence allowed between two pieces of a streamed answer.
    pub const IDLE: Duration = Duration::from_secs(90);
    /// TCP, proxy and TLS connect timeout to the assistant server.
    pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
    /// Time to wait for the response headers.
    pub const HEADER_TIMEOUT: Duration = Duration::from_secs(60);
    /// Rows of one `list_objects` result.
    pub const LIST_ROWS: usize = 100;
    /// Issues of one `list_issues` result.
    pub const ISSUES: usize = 50;
    /// Held Warning events of one `get_events` result without an object.
    pub const SCOPE_EVENTS: usize = 50;
    /// Bytes of log lines read by one `get_pod_logs`.
    pub const LOG_BYTES: usize = 32 * 1024;
    /// Characters of an error message from the server, and of a proposal reason.
    pub const MESSAGE_CHARS: usize = 300;
    /// Bytes of a non-2xx body read for its message.
    pub const ERROR_BODY_BYTES: usize = 64 * 1024;
    /// Bytes of a JSON answer, and of one SSE line or payload.
    pub const ANSWER_BODY_BYTES: usize = 1024 * 1024;
}

/// Why a question or a test failed: an `assistant.*` code (or the code of a cluster read)
/// and its parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssistantFailure {
    /// The code.
    pub code: Code,
    /// Its parameters.
    pub params: Params,
}

impl AssistantFailure {
    /// A failure without parameter.
    pub fn new(code: Code) -> Self {
        AssistantFailure {
            code,
            params: Params::new(),
        }
    }

    /// A failure with `params` (name, value).
    pub fn with(code: Code, params: &[(&str, String)]) -> Self {
        AssistantFailure {
            code,
            params: params
                .iter()
                .map(|(name, value)| ((*name).to_string(), value.clone()))
                .collect(),
        }
    }
}

/// `text` cut at `max` characters (at a char boundary).
pub(crate) fn cut_chars(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((index, _)) => text[..index].to_string(),
        None => text.to_string(),
    }
}
