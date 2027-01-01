//! The cluster assistant on the `kd-io` runtime: one service task, spawned once by
//! `Io::run`, reads the jobs of the engine thread (`assistant_host`) and runs each
//! question in a task of its own.
//!
//! - The key is read from the key store off the runtime (`spawn_blocking`): none is
//!   `assistant.no_key`, a refusal `assistant.keychain_failed`. It only goes into the
//!   credential source of the LLM transport, never into a log, an event or a file.
//! - The LLM transport is kept while the base URL, the key and the proxy do not change:
//!   the network one (hyper + rustls, the proxy of the session's resolved environment),
//!   or, over an in-process server (tests), the auth layer of the network one, so the same
//!   fake serves the cluster routes and `POST /v1/chat/completions`.
//! - The loop: at most 9 requests (8 tool rounds and the answer), 6 calls run per round
//!   (each with at most 16 KiB of arguments; a call not run is kept as `{}`), 96 000 tool
//!   characters per question (a read gets what is left), 160 KiB of history (the oldest
//!   whole exchanges go first), 1 MiB per request (past it the turn ends cut), 5 minutes
//!   per question. Every tool result is sealed (redacted, cut)
//!   before it enters the history. A question that stops, is cut or fails keeps its
//!   completed rounds and is closed with the text shown (or `[stopped before answering]`),
//!   so the history stays valid for the next one.
//! - The reads that need the cluster (`get_object`, `get_events` of an object with a
//!   known uid, `get_pod_logs`) use the transport of the session ([`AssistantSession`]):
//!   GETs only, at most 30 s each. Without a session they answer that the app is offline.
//!   A Secret is read in metadata form only (`fetch_object`), never with the full GET of
//!   the YAML tab or of "Afficher les valeurs", and the values the UI shows never come
//!   here (a test reads this file for their names).
//! - Logs (target `kd_shell::assistant`): one info line per question end and per test,
//!   one debug line per request (round, status, duration). Never the URL, the question,
//!   the model's text, a tool result or the key.

use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crossbeam_channel::Sender;
use kd_api::assistant::{AssistantTurn, TestResult, ToolCallId, ToolRead, ToolState, TurnEnd};
use kd_api::codes::param;
use kd_api::{Code, Params};
use kd_core::assistant::client::{in_process_transport, network_transport};
use kd_core::assistant::tools::{
    ARGUMENTS_TOO_LONG, BUDGET_USED, EventsArgs, LogsArgs, OFFLINE, ObjectArgs, TOO_MANY_CALLS,
    ToolArgs, WhyKind, error_result, fallback_read, logs_header, object_label, parse_call, shown,
};
use kd_core::assistant::wire::STOPPED_BEFORE_ANSWERING;
use kd_core::assistant::{
    AssistantFailure, Caps, Endpoint, History, LlmClient, PromptFacts, ResultCap, RoundOutcome,
    Sealed, ToolCall, WireMessage, hide_typed_values, kept_calls, seal, seal_at_most,
    seal_question, system_prompt,
};
use kd_core::live::{ApiTransport, ProxyEnv, params_of};
use kd_core::pod_logs::{LogOpen, LogRequest, LogStart, open_logs};
use kd_core::port_forward::CancellationToken;
use kd_core::resources::{ObjectOutcome, fetch_events, fetch_object};
use kd_core::yaml::object_yaml;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::{oneshot, watch};

use super::{Backend, EngineInput};
use crate::assistant::{ApiKey, ApiKeyStore, CheckedSettings};
use crate::assistant_host::{
    AssistantInput, AssistantJob, HeldAnswer, HeldQuery, Refusal, ResolvedObject, detail_event_line,
};

/// The log target of the assistant.
const TARGET: &str = "kd_shell::assistant";

/// The longest one read of the cluster may take.
const CLUSTER_READ_DEADLINE: Duration = Duration::from_secs(30);

/// The connected session the cluster reads run in, and the proxy of the resolved
/// environment (set by `Io` where it sets and clears its cluster session).
#[derive(Clone, Default)]
pub(crate) struct AssistantSession {
    /// The transport of the session, `None` outside a session.
    pub(crate) transport: Option<Arc<dyn ApiTransport>>,
    /// The proxy variables of the resolved login-shell environment.
    pub(crate) proxy_env: ProxyEnv,
}

/// What the service task is built from.
pub(crate) struct AssistantService {
    pub(crate) jobs: UnboundedReceiver<AssistantJob>,
    pub(crate) inputs: Sender<EngineInput>,
    pub(crate) backend: Backend,
    pub(crate) key_store: Arc<dyn ApiKeyStore>,
    pub(crate) session: watch::Receiver<AssistantSession>,
}

/// The conversation; `epoch` grows on each Clear, so that a question stopped by a Clear
/// does not write back its history.
#[derive(Default)]
struct Conversation {
    history: History,
    epoch: u64,
}

/// The LLM transport and what it was built for.
struct CachedTransport {
    base_url: String,
    key: ApiKey,
    proxy_env: ProxyEnv,
    transport: Arc<dyn ApiTransport>,
}

/// What the service and its question tasks share.
struct Shared {
    inputs: Sender<EngineInput>,
    backend: Backend,
    key_store: Arc<dyn ApiKeyStore>,
    session: watch::Receiver<AssistantSession>,
    conversation: Mutex<Conversation>,
    transport: Mutex<Option<CachedTransport>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    fn send(&self, input: AssistantInput) {
        let _ = self.inputs.send(EngineInput::Assistant(input));
    }

    /// The client of `settings`: the key, the endpoint, the transport.
    async fn client(&self, settings: &CheckedSettings) -> Result<LlmClient, AssistantFailure> {
        let store = Arc::clone(&self.key_store);
        let key = match tokio::task::spawn_blocking(move || store.read()).await {
            Ok(Ok(Some(key))) => key,
            Ok(Ok(None)) => return Err(AssistantFailure::new(Code::AssistantNoKey)),
            Ok(Err(error)) => {
                let (code, params) = error.code();
                return Err(AssistantFailure { code, params });
            }
            Err(_) => return Err(AssistantFailure::new(Code::AssistantKeychainFailed)),
        };
        let endpoint = Endpoint::parse(&settings.base_url)
            .ok_or_else(|| AssistantFailure::new(Code::AssistantInvalidUrl))?;
        let transport = self.transport(&endpoint, &settings.base_url, key)?;
        Ok(LlmClient::new(transport, endpoint, settings.model.clone()))
    }

    /// The LLM transport, built again only when the URL, the key or the proxy changed.
    fn transport(
        &self,
        endpoint: &Endpoint,
        base_url: &str,
        key: ApiKey,
    ) -> Result<Arc<dyn ApiTransport>, AssistantFailure> {
        let proxy_env = self.session.borrow().proxy_env.clone();
        let mut cached = lock(&self.transport);
        if let Some(cached) = cached.as_ref()
            && cached.base_url == base_url
            && cached.key.expose() == key.expose()
            && cached.proxy_env == proxy_env
        {
            return Ok(Arc::clone(&cached.transport));
        }
        let transport = match &self.backend {
            Backend::InProcess(server) => in_process_transport(Arc::clone(server), key.expose()),
            Backend::Network => network_transport(endpoint, key.expose(), proxy_env.clone())?,
        };
        *cached = Some(CachedTransport {
            base_url: base_url.to_string(),
            key,
            proxy_env,
            transport: Arc::clone(&transport),
        });
        Ok(transport)
    }

    /// A copy of the history to work on, and its epoch.
    fn snapshot(&self) -> (History, u64) {
        let conversation = lock(&self.conversation);
        (conversation.history.clone(), conversation.epoch)
    }

    /// Writes back the history of a question, unless a Clear came meanwhile.
    fn commit(&self, history: History, epoch: u64) {
        let mut conversation = lock(&self.conversation);
        if conversation.epoch == epoch {
            conversation.history = history;
        }
    }

    fn clear(&self) {
        let mut conversation = lock(&self.conversation);
        conversation.history.clear();
        conversation.epoch = conversation.epoch.wrapping_add(1);
    }
}

/// The service task: reads the jobs until the engine thread is gone.
pub(crate) async fn serve(service: AssistantService) {
    let AssistantService {
        mut jobs,
        inputs,
        backend,
        key_store,
        session,
    } = service;
    let shared = Arc::new(Shared {
        inputs,
        backend,
        key_store,
        session,
        conversation: Mutex::new(Conversation::default()),
        transport: Mutex::new(None),
    });
    let mut running: Option<(AssistantTurn, CancellationToken)> = None;
    while let Some(job) = jobs.recv().await {
        match job {
            AssistantJob::Ask {
                turn,
                text,
                settings,
                facts,
            } => {
                let stop = CancellationToken::new();
                running = Some((turn, stop.clone()));
                let shared = Arc::clone(&shared);
                tokio::spawn(async move {
                    run_question(&shared, turn, &text, &settings, &facts, stop).await;
                });
            }
            AssistantJob::Stop { turn } => {
                if let Some((running_turn, stop)) = &running
                    && *running_turn == turn
                {
                    stop.cancel();
                }
            }
            AssistantJob::Clear => {
                if let Some((_, stop)) = running.take() {
                    stop.cancel();
                }
                shared.clear();
            }
            AssistantJob::Test { settings } => {
                let shared = Arc::clone(&shared);
                tokio::spawn(async move { run_test(&shared, &settings).await });
            }
        }
    }
}

/// The figures of the log line of a question.
#[derive(Debug, Default)]
struct TurnFigures {
    status: u16,
    rounds: u8,
    tools: u32,
}

/// Runs one question, then sends its end and writes its log line.
async fn run_question(
    shared: &Shared,
    turn: AssistantTurn,
    text: &str,
    settings: &CheckedSettings,
    facts: &PromptFacts,
    stop: CancellationToken,
) {
    let started = tokio::time::Instant::now();
    let mut figures = TurnFigures::default();
    // The key store may wait for the user (a Keychain prompt). A stop does not: the read goes
    // on in its thread, and its answer is dropped.
    let client = tokio::select! {
        biased;
        () = stop.cancelled() => None,
        client = shared.client(settings) => Some(client),
    };
    let end = match client {
        None => TurnEnd::Stopped,
        Some(Err(failure)) => TurnEnd::Failed {
            code: failure.code,
            params: failure.params,
        },
        Some(Ok(client)) => {
            let (mut history, epoch) = shared.snapshot();
            let sealed = seal_question(text);
            shared.send(AssistantInput::Started {
                turn,
                hidden: sealed.hidden(),
            });
            history.push(WireMessage::User(sealed));
            // The deadline of the question cancels a child of the stop token: a stop by
            // the user is told apart from the deadline.
            let cancel = stop.child_token();
            let deadline = {
                let cancel = cancel.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(Caps::TURN).await;
                    cancel.cancel();
                })
            };
            let mut question = Question {
                shared,
                turn,
                client: &client,
                system: system_prompt(facts),
                stop: &stop,
                cancel,
                figures: &mut figures,
                next_call: 0,
                used_chars: 0,
            };
            let end = question.run(&mut history).await;
            deadline.abort();
            shared.commit(history, epoch);
            end
        }
    };
    let end_label = match &end {
        TurnEnd::Done => "done",
        TurnEnd::Stopped => "stopped",
        TurnEnd::Cut => "cut",
        TurnEnd::TooManySteps { .. } => "too_many_steps",
        TurnEnd::Failed { code, .. } => code.as_str(),
    };
    tracing::info!(
        target: TARGET,
        turn = turn.0,
        end = end_label,
        status = figures.status,
        duration_ms = millis(started.elapsed()),
        rounds = figures.rounds,
        tools = figures.tools,
        "assistant turn ended"
    );
    shared.send(AssistantInput::Ended { turn, end });
}

/// Runs the test request, then sends its result and writes its log line. [`Caps::IDLE`] is the
/// limit of the request, not of the read of the key: the key store may wait for the user.
async fn run_test(shared: &Shared, settings: &CheckedSettings) {
    let started = tokio::time::Instant::now();
    let (result, status) = match shared.client(settings).await {
        Err(failure) => (Err(failure), 0),
        Ok(client) => tokio::time::timeout(Caps::IDLE, client.test())
            .await
            .unwrap_or_else(|_| {
                (
                    Err(AssistantFailure::with(
                        Code::AssistantTimeout,
                        &[(param::SECONDS, Caps::IDLE.as_secs().to_string())],
                    )),
                    0,
                )
            }),
    };
    let result = match result {
        Ok(()) => TestResult::Ok,
        Err(failure) => TestResult::Failed {
            code: failure.code,
            params: failure.params,
        },
    };
    let label = match &result {
        TestResult::Ok => "ok",
        TestResult::Failed { code, .. } => code.as_str(),
    };
    tracing::info!(
        target: TARGET,
        status,
        duration_ms = millis(started.elapsed()),
        result = label,
        "assistant test"
    );
    shared.send(AssistantInput::Tested { result });
}

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

/// One question that runs.
struct Question<'a> {
    shared: &'a Shared,
    turn: AssistantTurn,
    client: &'a LlmClient,
    system: String,
    /// The stop of the user.
    stop: &'a CancellationToken,
    /// The stop of the user or the deadline of the question.
    cancel: CancellationToken,
    figures: &'a mut TurnFigures,
    next_call: u16,
    used_chars: usize,
}

/// What one tool read gave.
struct Executed {
    /// The resolved kind name, for the tool line.
    kind_name: Option<String>,
    /// The container read, for the tool line of the logs.
    container: Option<String>,
    result: Result<Content, Refusal>,
}

/// A result text before it is sealed.
struct Content {
    text: String,
    cap: ResultCap,
    /// Values hidden before the redaction (literal env values).
    hidden: u32,
}

impl Content {
    fn start(text: String) -> Content {
        Content {
            text,
            cap: ResultCap::KeepStart,
            hidden: 0,
        }
    }
}

impl Executed {
    fn text(text: String, kind_name: Option<String>) -> Executed {
        Executed {
            kind_name,
            container: None,
            result: Ok(Content::start(text)),
        }
    }

    fn refused(refusal: Refusal, kind_name: Option<String>) -> Executed {
        Executed {
            kind_name,
            container: None,
            result: Err(refusal),
        }
    }
}

/// A read cut short by a stop. Its tool line gets no end: it stays `Running`, and the UI
/// marks the lines of a stopped turn.
fn stopped_refusal() -> Refusal {
    Refusal::new("the user stopped the question.", Code::AssistantNotReady)
}

fn offline_refusal() -> Refusal {
    Refusal::new(OFFLINE, Code::AssistantOffline)
}

/// A read of an object, or of its Events, that the cluster failed: `params` says of what, and
/// the HTTP status when there is one.
fn read_failed(code: Code, params: Params) -> Refusal {
    let status = params.get(param::STATUS);
    let status = status.map_or(String::new(), |status| format!(", HTTP {status}"));
    Refusal {
        sentence: format!("the read failed ({}{status}).", code.as_str()),
        code,
        params,
    }
}

/// The tool line of parsed arguments (`None` for the proposals).
fn read_of(args: &ToolArgs) -> Option<ToolRead> {
    match args {
        ToolArgs::List(args) => Some(ToolRead::List {
            kind: shown(&args.kind),
            namespace: args.namespace.as_deref().map(shown),
        }),
        ToolArgs::Object(args) => Some(ToolRead::Object {
            kind: shown(&args.kind),
            namespace: args.namespace.as_deref().map(shown),
            name: shown(&args.name),
        }),
        ToolArgs::Events(EventsArgs::Object(args)) => Some(ToolRead::ObjectEvents {
            kind: shown(&args.kind),
            namespace: args.namespace.as_deref().map(shown),
            name: shown(&args.name),
        }),
        ToolArgs::Events(EventsArgs::Scope { namespace }) => Some(ToolRead::ScopeEvents {
            namespace: namespace.as_deref().map(shown),
        }),
        ToolArgs::Logs(args) => Some(ToolRead::Logs {
            namespace: shown(&args.namespace),
            pod: shown(&args.pod),
            container: args.container.as_deref().map(shown).unwrap_or_default(),
            lines: args.lines,
            previous: args.previous,
        }),
        ToolArgs::Why(args) => Some(ToolRead::Why {
            kind: match args.kind {
                WhyKind::Pod => "Pod".to_string(),
                WhyKind::ExternalSecret => "ExternalSecret".to_string(),
            },
            namespace: shown(&args.namespace),
            name: shown(&args.name),
        }),
        ToolArgs::Issues => Some(ToolRead::Issues),
        ToolArgs::ProposeDelete(_) | ToolArgs::ProposePortForward(_) => None,
    }
}

/// The tool line with the resolved kind name and container.
fn resolved_read(read: ToolRead, kind_name: Option<&str>, container: Option<&str>) -> ToolRead {
    match read {
        ToolRead::List { kind, namespace } => ToolRead::List {
            kind: kind_name.map_or(kind, str::to_string),
            namespace,
        },
        ToolRead::Object {
            kind,
            namespace,
            name,
        } => ToolRead::Object {
            kind: kind_name.map_or(kind, str::to_string),
            namespace,
            name,
        },
        ToolRead::ObjectEvents {
            kind,
            namespace,
            name,
        } => ToolRead::ObjectEvents {
            kind: kind_name.map_or(kind, str::to_string),
            namespace,
            name,
        },
        ToolRead::Logs {
            namespace,
            pod,
            container: asked,
            lines,
            previous,
        } => ToolRead::Logs {
            namespace,
            pod,
            container: container.map_or(asked, shown),
            lines,
            previous,
        },
        other => other,
    }
}

impl Question<'_> {
    /// The rounds of the question; returns how it ended.
    async fn run(&mut self, history: &mut History) -> TurnEnd {
        for request in 1..=Caps::REQUESTS {
            let round = u8::try_from(request).unwrap_or(u8::MAX);
            history.trim(Caps::HISTORY_BYTES);
            let mark = history.len();
            let inputs = self.shared.inputs.clone();
            let turn = self.turn;
            let mut on_delta = move |delta: &str| {
                let _ = inputs.send(EngineInput::Assistant(AssistantInput::Text {
                    turn,
                    round,
                    text: delta.to_string(),
                }));
            };
            let report = self
                .client
                .stream_round(
                    &self.system,
                    history.messages(),
                    round,
                    &self.cancel,
                    &mut on_delta,
                )
                .await;
            self.figures.rounds = round;
            self.figures.status = report.status;
            tracing::debug!(
                target: TARGET,
                round,
                status = report.status,
                duration_ms = millis(report.duration),
                "assistant request"
            );
            match report.outcome {
                RoundOutcome::Answer { text } => {
                    history.push(WireMessage::AssistantText(text));
                    return TurnEnd::Done;
                }
                RoundOutcome::Tools { text, calls } => {
                    if request == Caps::REQUESTS {
                        close(history, mark, &text);
                        return TurnEnd::TooManySteps {
                            rounds: Caps::TOOL_ROUNDS,
                        };
                    }
                    // A call that is not run is kept with `{}` as its arguments.
                    history.push(WireMessage::AssistantCalls {
                        text: (!text.is_empty()).then(|| text.clone()),
                        calls: kept_calls(&calls),
                    });
                    for (index, call) in calls.iter().enumerate() {
                        if self.cancel.is_cancelled() {
                            close(history, mark, &text);
                            return self.cancelled();
                        }
                        let content = self.run_call(call, index).await;
                        history.push(WireMessage::Tool {
                            call_id: call.id.clone(),
                            content,
                        });
                    }
                }
                RoundOutcome::Cut { text } => {
                    close(history, mark, &text);
                    return TurnEnd::Cut;
                }
                RoundOutcome::Stopped { text } => {
                    close(history, mark, &text);
                    return self.cancelled();
                }
                RoundOutcome::Failed { text, failure } => {
                    close(history, mark, &text);
                    return TurnEnd::Failed {
                        code: failure.code,
                        params: failure.params,
                    };
                }
            }
        }
        TurnEnd::TooManySteps {
            rounds: Caps::TOOL_ROUNDS,
        }
    }

    /// A stop of the user, or the deadline of the question.
    fn cancelled(&self) -> TurnEnd {
        if self.stop.is_cancelled() {
            TurnEnd::Stopped
        } else {
            TurnEnd::Failed {
                code: Code::AssistantTimeout,
                params: Params::from([(
                    param::SECONDS.to_string(),
                    Caps::TURN.as_secs().to_string(),
                )]),
            }
        }
    }

    fn send_tool(&self, call: ToolCallId, read: ToolRead, state: ToolState) {
        self.shared.send(AssistantInput::Tool {
            turn: self.turn,
            call,
            read,
            state,
        });
    }

    /// Runs one call (or refuses it) and seals its result.
    async fn run_call(&mut self, call: &ToolCall, index: usize) -> Sealed {
        let id = ToolCallId(self.next_call);
        self.next_call = self.next_call.saturating_add(1);
        let parsed = if call.too_long() {
            Err(ARGUMENTS_TOO_LONG.to_string())
        } else {
            parse_call(&call.name, &call.arguments)
        };
        let read = match &parsed {
            Ok(args) => read_of(args),
            Err(_) => fallback_read(&call.name, &call.arguments),
        };
        // A read gets at most what is left of the question's budget.
        let room = Caps::QUESTION_TOOL_CHARS.saturating_sub(self.used_chars);
        let refusal = if index >= Caps::CALLS_PER_ROUND {
            Some(TOO_MANY_CALLS.to_string())
        } else if room < Caps::MIN_RESULT_ROOM {
            Some(BUDGET_USED.to_string())
        } else {
            None
        };
        let args = match (refusal, parsed) {
            (None, Ok(args)) => args,
            (Some(sentence), _) | (None, Err(sentence)) => {
                if let Some(read) = read {
                    let state = ToolState::Failed {
                        code: Code::AssistantInvalidCall,
                        params: Params::new(),
                    };
                    self.send_tool(id, read, state);
                }
                return seal(&error_result(&sentence), ResultCap::KeepStart);
            }
        };
        if let Some(read) = &read {
            self.send_tool(id, read.clone(), ToolState::Running);
        }
        self.figures.tools = self.figures.tools.saturating_add(1);
        let executed = self.execute(id, args).await;
        let read = read.map(|read| {
            resolved_read(
                read,
                executed.kind_name.as_deref(),
                executed.container.as_deref(),
            )
        });
        match executed.result {
            Ok(content) => {
                let sealed = seal_at_most(&content.text, content.cap, room)
                    .with_extra_hidden(content.hidden);
                self.used_chars = self
                    .used_chars
                    .saturating_add(usize::try_from(sealed.chars()).unwrap_or(usize::MAX));
                if let Some(read) = read {
                    let state = ToolState::Done {
                        chars: sealed.chars(),
                        hidden: sealed.hidden(),
                    };
                    self.send_tool(id, read, state);
                }
                sealed
            }
            Err(refusal) => {
                if let Some(read) = read
                    && !self.cancel.is_cancelled()
                {
                    let state = ToolState::Failed {
                        code: refusal.code,
                        params: refusal.params,
                    };
                    self.send_tool(id, read, state);
                }
                seal(&error_result(&refusal.sentence), ResultCap::KeepStart)
            }
        }
    }

    async fn execute(&self, call: ToolCallId, args: ToolArgs) -> Executed {
        match args {
            ToolArgs::List(args) => self.held_text(HeldQuery::List(args)).await,
            ToolArgs::Object(args) => self.get_object(args).await,
            ToolArgs::Events(EventsArgs::Scope { namespace }) => {
                self.held_text(HeldQuery::ScopeEvents { namespace }).await
            }
            ToolArgs::Events(EventsArgs::Object(args)) => self.object_events(args).await,
            ToolArgs::Logs(args) => self.logs(args).await,
            ToolArgs::Why(args) => self.held_text(HeldQuery::Why(args)).await,
            ToolArgs::Issues => self.held_text(HeldQuery::Issues).await,
            ToolArgs::ProposeDelete(args) => {
                self.held_text(HeldQuery::ProposeDelete {
                    turn: self.turn,
                    call,
                    args,
                })
                .await
            }
            ToolArgs::ProposePortForward(args) => {
                self.held_text(HeldQuery::ProposePortForward {
                    turn: self.turn,
                    call,
                    args,
                })
                .await
            }
        }
    }

    /// Asks the engine thread; a host that is gone is `assistant.not_ready`.
    async fn held(&self, query: HeldQuery) -> HeldAnswer {
        let (reply, answer) = oneshot::channel();
        let not_ready = || {
            HeldAnswer::Refused(Refusal::new(
                "the app could not answer this read now.",
                Code::AssistantNotReady,
            ))
        };
        let input = EngineInput::Assistant(AssistantInput::Query { query, reply });
        if self.shared.inputs.send(input).is_err() {
            return not_ready();
        }
        tokio::select! {
            answer = answer => answer.unwrap_or_else(|_| not_ready()),
            () = self.cancel.cancelled() => HeldAnswer::Refused(stopped_refusal()),
        }
    }

    /// A read the engine answers with a text (or a proposal).
    async fn held_text(&self, query: HeldQuery) -> Executed {
        match self.held(query).await {
            HeldAnswer::Text { text, kind_name } => Executed::text(text, kind_name),
            HeldAnswer::Proposed { text } => Executed::text(text.to_string(), None),
            HeldAnswer::Refused(refusal) => Executed::refused(refusal, None),
            HeldAnswer::Resolved(_) => Executed::refused(
                Refusal::new(
                    "the app could not answer this read now.",
                    Code::AssistantNotReady,
                ),
                None,
            ),
        }
    }

    /// The object of a read, as the engine knows it.
    async fn resolve(
        &self,
        kind: &str,
        namespace: Option<String>,
        name: &str,
    ) -> Result<ResolvedObject, Refusal> {
        let query = HeldQuery::Resolve {
            kind: kind.to_string(),
            namespace,
            name: name.to_string(),
        };
        match self.held(query).await {
            HeldAnswer::Resolved(resolved) => Ok(*resolved),
            HeldAnswer::Refused(refusal) => Err(refusal),
            HeldAnswer::Text { .. } | HeldAnswer::Proposed { .. } => Err(Refusal::new(
                "the app could not answer this read now.",
                Code::AssistantNotReady,
            )),
        }
    }

    /// The transport of the session, `None` when offline.
    fn session_transport(&self) -> Option<Arc<dyn ApiTransport>> {
        self.shared.session.borrow().transport.clone()
    }

    /// One read of the cluster: at most [`CLUSTER_READ_DEADLINE`], stopped with the question.
    async fn cluster<T>(&self, read: impl Future<Output = T>) -> Result<T, Refusal> {
        tokio::select! {
            result = tokio::time::timeout(CLUSTER_READ_DEADLINE, read) => result.map_err(|_| {
                Refusal::new(
                    format!(
                        "the cluster did not answer within {} s.",
                        CLUSTER_READ_DEADLINE.as_secs()
                    ),
                    Code::WatchUnreachable,
                )
            }),
            () = self.cancel.cancelled() => Err(stopped_refusal()),
        }
    }

    async fn get_object(&self, args: ObjectArgs) -> Executed {
        let resolved = match self.resolve(&args.kind, args.namespace, &args.name).await {
            Ok(resolved) => resolved,
            Err(refusal) => return Executed::refused(refusal, None),
        };
        let kind_name = Some(resolved.kind_name.clone());
        let Some(transport) = self.session_transport() else {
            return Executed::refused(offline_refusal(), kind_name);
        };
        let fetched = self
            .cluster(fetch_object(&*transport, &resolved.resource, &resolved.key))
            .await;
        let result = match fetched {
            Err(refusal) => Err(refusal),
            Ok(ObjectOutcome::Found(mut object)) => {
                let hidden = hide_typed_values(&mut object);
                let mut text = object_yaml(resolved.key.kind, &object).as_str().to_string();
                if let Some(line) = &resolved.keys_line {
                    if !text.is_empty() && !text.ends_with('\n') {
                        text.push('\n');
                    }
                    text.push_str(line);
                }
                Ok(Content {
                    text,
                    cap: ResultCap::KeepStart,
                    hidden,
                })
            }
            Ok(ObjectOutcome::Absent) => Err(Refusal::absent(&resolved.kind_name, &resolved.key)),
            Ok(ObjectOutcome::Forbidden(params)) => Err(Refusal {
                sentence: "the user of this context may not read this object (403 Forbidden)."
                    .to_string(),
                code: Code::RbacForbidden,
                params,
            }),
            Ok(ObjectOutcome::Failed(code, params)) => Err(read_failed(code, params)),
        };
        Executed {
            kind_name,
            container: None,
            result,
        }
    }

    async fn object_events(&self, args: ObjectArgs) -> Executed {
        let resolved = match self.resolve(&args.kind, args.namespace, &args.name).await {
            Ok(resolved) => resolved,
            Err(refusal) => return Executed::refused(refusal, None),
        };
        let kind_name = Some(resolved.kind_name.clone());
        let label = object_label(resolved.key.namespace.as_deref(), &resolved.key.name);
        let lines = match &resolved.uid {
            None => resolved.held_events.clone(),
            Some(uid) => {
                let Some(transport) = self.session_transport() else {
                    return Executed::refused(offline_refusal(), kind_name);
                };
                let namespace = resolved.key.namespace.as_deref();
                let read = self.cluster(fetch_events(&*transport, &resolved.key, uid));
                let read = read.await.and_then(|events| {
                    events.map_err(|failed| match failed {
                        (Code::RbacForbidden, _) => Refusal::events(namespace),
                        (code, status) => read_failed(
                            code,
                            params_of([
                                (param::KIND, Some(resolved.kind_name.clone())),
                                (param::NAMESPACE, resolved.key.namespace.clone()),
                                (param::NAME, Some(resolved.key.name.clone())),
                                (param::STATUS, status.map(|status| status.to_string())),
                            ]),
                        ),
                    })
                });
                // The newest first.
                let events = match read {
                    Ok(events) => events,
                    Err(refusal) => return Executed::refused(refusal, kind_name),
                };
                events
                    .iter()
                    .take(Caps::SCOPE_EVENTS)
                    .map(|event| detail_event_line(event, &resolved.kind_name, &label))
                    .collect()
            }
        };
        let text = if lines.is_empty() {
            format!("No event for {} {label}.", resolved.kind_name)
        } else {
            format!(
                "Events of {} {label}, newest first:\n{}",
                resolved.kind_name,
                lines.join("\n")
            )
        };
        Executed::text(text, kind_name)
    }

    async fn logs(&self, args: LogsArgs) -> Executed {
        let resolved = match self
            .resolve("Pod", Some(args.namespace.clone()), &args.pod)
            .await
        {
            Ok(resolved) => resolved,
            Err(refusal) => return Executed::refused(refusal, None),
        };
        let Some(container) = args.container.clone().or(resolved.log_container) else {
            return Executed::refused(
                Refusal::new(
                    "the app does not hold this Pod, so it does not know its containers; give the container.",
                    Code::AssistantInvalidCall,
                ),
                None,
            );
        };
        let executed = |result| Executed {
            kind_name: None,
            container: Some(container.clone()),
            result,
        };
        let Some(transport) = self.session_transport() else {
            return executed(Err(offline_refusal()));
        };
        let request = LogRequest {
            namespace: args.namespace.clone(),
            pod: args.pod.clone(),
            container: container.clone(),
            previous: args.previous,
            follow: false,
            start: LogStart::Tail(u32::from(args.lines)),
        };
        let opened = match self.cluster(open_logs(&*transport, &request)).await {
            Ok(opened) => opened,
            Err(refusal) => return executed(Err(refusal)),
        };
        let result = match opened {
            LogOpen::Streaming(mut reader) => {
                let mut lines: Vec<String> = Vec::new();
                let mut bytes = 0usize;
                while bytes < Caps::LOG_BYTES {
                    match self.cluster(reader.next_batch()).await {
                        Ok(Some(Ok(batch))) => {
                            for line in batch {
                                bytes = bytes.saturating_add(line.text.len() + 1);
                                lines.push(line.text);
                            }
                        }
                        // The end, an interrupted body or a silent stream: what was read.
                        Ok(None | Some(Err(_))) => break,
                        Err(refusal) if self.cancel.is_cancelled() => {
                            return executed(Err(refusal));
                        }
                        Err(_) => break,
                    }
                }
                drop(reader);
                let header = logs_header(&args.namespace, &args.pod, &container, lines.len());
                let text = if lines.is_empty() {
                    format!("{header}\n(no log line)")
                } else {
                    format!("{header}\n{}", lines.join("\n"))
                };
                Ok(Content {
                    text,
                    cap: ResultCap::KeepEnd,
                    hidden: 0,
                })
            }
            LogOpen::WaitingToStart { reason } => Ok(Content::start(format!(
                "Pod {}/{}, container {container}: the container is waiting to start{}; there is no log yet.",
                args.namespace,
                args.pod,
                reason
                    .map(|reason| format!(" ({reason})"))
                    .unwrap_or_default()
            ))),
            LogOpen::Failed { code, params } => Err(Refusal {
                sentence: format!("the logs cannot be read ({}).", code.as_str()),
                code,
                params,
            }),
            LogOpen::Interrupted { code, params } => Err(Refusal {
                sentence: format!("the log read was interrupted ({}).", code.as_str()),
                code,
                params,
            }),
        };
        executed(result)
    }
}

/// Drops the round in flight and closes the exchange with the text shown.
fn close(history: &mut History, mark: usize, text: &str) {
    history.truncate(mark);
    let text = if text.is_empty() {
        STOPPED_BEFORE_ANSWERING.to_string()
    } else {
        text.to_string()
    };
    history.push(WireMessage::AssistantText(text));
}
