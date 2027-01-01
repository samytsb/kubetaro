//! The cluster assistant of one live host, on the engine thread. Private: it reads the
//! engine and the generic browser (kd-core).
//!
//! - [`Command::AssistantAsk`] goes through three gates, in order, each refusal being an
//!   [`Event::AssistantTurnEnded`] with `Failed`: the settings of the preferences
//!   (`assistant.not_configured`, `assistant.invalid_url`), a saved key
//!   (`assistant.no_key`), no turn running (`assistant.not_ready`). Then the io side runs
//!   the turn ([`AssistantJob::Ask`], `live_runtime::assistant_io`). Offline is not
//!   refused: the tools that read what the app holds still work.
//! - An Ask is stale only when its `context_gen` is not the engine's (never on `view_gen`):
//!   it is answered `assistant.not_ready`, so the UI never waits forever. Stop, Clear and
//!   Test are never stale; Test goes through the first two gates (a refusal is an
//!   [`Event::AssistantTested`] with `Failed`).
//! - The io side asks the engine for what it holds ([`HeldQuery`], answered at once on
//!   this thread): rows, the uid and log container of an object, the Warning events, the
//!   "Why?" chain, the issues, and the two proposals. A proposal only becomes an
//!   [`Event::AssistantProposal`]: it never reaches the protected actions nor the
//!   port-forwards; a click on its card sends the usual commands.
//! - The events wait in an outbox flushed each tick; consecutive texts of one round are
//!   joined into one event.

use std::collections::{BTreeSet, VecDeque};
use std::sync::Arc;

use kd_api::assistant::{
    AssistantTurn, MAX_QUESTION_CHARS, Proposal, TestResult, ToolCallId, ToolRead, ToolState,
    TurnEnd,
};
use kd_api::codes::param;
use kd_api::detail::DetailEventType;
use kd_api::issues::IssueList;
use kd_api::port_forward::ForwardKind;
use kd_api::resources::CellValue;
use kd_api::rows::Severity;
use kd_api::text::display_safe;
use kd_api::{
    Code, Command, Event, EventMessage, Generation, Kind, KindList, ObjectKey, Params, ResourceId,
    ResourceKind, UnixMillis,
};
use kd_catalog::Catalog;
use kd_core::assistant::tools::{
    EventLine, ListArgs, NOT_HELD_NOTE, PROPOSED_DELETE, PROPOSED_PORT_FORWARD, ProposeDeleteArgs,
    ProposePortForwardArgs, WhyArgs, WhyKind, object_label, rfc3339,
};
use kd_core::assistant::wire::clean_message;
use kd_core::assistant::{Caps, PromptFacts};
use kd_core::chain::compute_chain;
use kd_core::detail::{container_views, default_log_container};
use kd_core::engine::Engine;
use kd_core::model::event::EventType;
use kd_core::model::{EventCompact, KeyNames, State, Sym, Uid};
use serde_json::{Map, Value, json};
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::oneshot;

use crate::assistant::{ApiKeyStore, CheckedSettings, checked_settings, has_key};
use crate::detail::EventSink;
use crate::kinds::KindHost;
use crate::settings::PreferencesWriter;

/// What the io side must do.
pub(crate) enum AssistantJob {
    /// Run one question.
    Ask {
        turn: AssistantTurn,
        /// The question, at most [`MAX_QUESTION_CHARS`] characters.
        text: String,
        settings: CheckedSettings,
        facts: PromptFacts,
    },
    /// Stop the question `turn` if it runs.
    Stop { turn: AssistantTurn },
    /// Stop the question that runs and forget the conversation.
    Clear,
    /// Send the tiny test request.
    Test { settings: CheckedSettings },
}

/// What the io side sends to the engine thread, in order.
pub(crate) enum AssistantInput {
    /// The question was accepted.
    Started { turn: AssistantTurn, hidden: u32 },
    /// Text of the answer to append.
    Text {
        turn: AssistantTurn,
        round: u8,
        text: String,
    },
    /// A tool line.
    Tool {
        turn: AssistantTurn,
        call: ToolCallId,
        read: ToolRead,
        state: ToolState,
    },
    /// A question about what the engine holds; answered at once.
    Query {
        query: HeldQuery,
        reply: oneshot::Sender<HeldAnswer>,
    },
    /// The turn ended (always the last input of a turn).
    Ended { turn: AssistantTurn, end: TurnEnd },
    /// The test request ended.
    Tested { result: TestResult },
}

/// A question of the io side about what the engine holds.
pub(crate) enum HeldQuery {
    /// `list_objects`.
    List(ListArgs),
    /// The object of a read (`get_object`, `get_events` of one object, `get_pod_logs`).
    Resolve {
        kind: String,
        namespace: Option<String>,
        name: String,
    },
    /// `get_events` of a namespace (or of the whole context): the held Warning events.
    ScopeEvents { namespace: Option<String> },
    /// `get_why`.
    Why(WhyArgs),
    /// `list_issues`.
    Issues,
    /// `propose_delete`: a card, nothing else.
    ProposeDelete {
        turn: AssistantTurn,
        call: ToolCallId,
        args: ProposeDeleteArgs,
    },
    /// `propose_port_forward`: a card, nothing else.
    ProposePortForward {
        turn: AssistantTurn,
        call: ToolCallId,
        args: ProposePortForwardArgs,
    },
}

/// Why a read was refused: the sentence for the model (without `Error: `) and the code of
/// the tool line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Refusal {
    pub(crate) sentence: String,
    pub(crate) code: Code,
    pub(crate) params: Params,
}

impl Refusal {
    /// A refusal without parameter.
    pub(crate) fn new(sentence: impl Into<String>, code: Code) -> Refusal {
        Refusal {
            sentence: sentence.into(),
            code,
            params: Params::new(),
        }
    }

    /// `assistant.absent`: `kind_name` `key` is not in this context.
    pub(crate) fn absent(kind_name: &str, key: &ObjectKey) -> Refusal {
        Refusal {
            sentence: format!(
                "{kind_name} {} does not exist in this context.",
                object_label(key.namespace.as_deref(), &key.name)
            ),
            code: Code::AssistantAbsent,
            params: Params::from([
                (param::KIND.to_string(), kind_name.to_string()),
                (param::NAME.to_string(), key.name.clone()),
            ]),
        }
    }

    /// `rbac.forbidden`: the Events of `namespace` (every one without it) cannot be read.
    pub(crate) fn events(namespace: Option<&str>) -> Refusal {
        let mut params = Params::from([
            (param::VERB.to_string(), "list".to_string()),
            (param::RESOURCE.to_string(), "events".to_string()),
        ]);
        if let Some(namespace) = namespace {
            params.insert(param::NAMESPACE.to_string(), namespace.to_string());
        }
        Refusal {
            sentence: "the user of this context may not read these events (403 Forbidden)."
                .to_string(),
            code: Code::RbacForbidden,
            params,
        }
    }
}

/// The object of a read, as the engine knows it.
#[derive(Debug, Clone)]
pub(crate) struct ResolvedObject {
    /// The resolved English kind name (`Pod`, `Deployment`).
    pub(crate) kind_name: String,
    /// Its kind, for the GET.
    pub(crate) resource: ResourceKind,
    /// Its key.
    pub(crate) key: ObjectKey,
    /// Its uid, found as the delete dialog finds it (open detail, engine, tables).
    pub(crate) uid: Option<String>,
    /// A Secret: the line `# keys: a, b` added under its YAML.
    pub(crate) keys_line: Option<String>,
    /// A held Pod: the container whose logs the app shows first.
    pub(crate) log_container: Option<String>,
    /// The held events of the object, newest first (one line each).
    pub(crate) held_events: Vec<String>,
}

/// The answer to a [`HeldQuery`].
pub(crate) enum HeldAnswer {
    /// A result text, and the resolved kind name when the read named a kind.
    Text {
        text: String,
        kind_name: Option<String>,
    },
    /// The object of a read.
    Resolved(Box<ResolvedObject>),
    /// A card is shown; the text for the model.
    Proposed { text: &'static str },
    /// The read is refused.
    Refused(Refusal),
}

/// What a query reads, borrowed from the engine thread.
pub(crate) struct Held<'a> {
    pub(crate) engine: &'a Engine,
    pub(crate) kinds: &'a KindHost,
    /// The context of the host.
    pub(crate) context: Option<&'a str>,
    /// The host is connected, and its watches reach the cluster.
    pub(crate) connected: bool,
    pub(crate) now: UnixMillis,
}

/// Whether a command is one of the assistant commands.
pub(crate) fn is_assistant_command(command: &Command) -> bool {
    matches!(
        command,
        Command::AssistantAsk { .. }
            | Command::AssistantStop { .. }
            | Command::AssistantClear
            | Command::AssistantTest
    )
}

/// The assistant of one host, on the engine thread.
pub(crate) struct AssistantHost {
    jobs: UnboundedSender<AssistantJob>,
    preferences: Option<PreferencesWriter>,
    /// Asked only whether it keeps a key in memory (it never blocks for that).
    key_store: Arc<dyn ApiKeyStore>,
    /// The question that runs, from its accepted Ask to its `Ended`.
    running: Option<AssistantTurn>,
    outbox: VecDeque<Event>,
}

impl AssistantHost {
    /// The assistant of a host whose io side reads `jobs`.
    pub(crate) fn new(
        jobs: UnboundedSender<AssistantJob>,
        preferences: Option<PreferencesWriter>,
        key_store: Arc<dyn ApiKeyStore>,
    ) -> Self {
        AssistantHost {
            jobs,
            preferences,
            key_store,
            running: None,
            outbox: VecDeque::new(),
        }
    }

    /// Handles an assistant command; `stale`: its `context_gen` is not the engine's.
    pub(crate) fn handle(&mut self, command: &Command, stale: bool, held: &Held<'_>) {
        match command {
            Command::AssistantAsk {
                turn,
                text,
                focus,
                language,
            } => {
                if stale {
                    self.refuse(*turn, Code::AssistantNotReady);
                    return;
                }
                let settings = match self.settings() {
                    Ok(settings) => settings,
                    Err(code) => {
                        self.refuse(*turn, code);
                        return;
                    }
                };
                if self.running.is_some() {
                    self.refuse(*turn, Code::AssistantNotReady);
                    return;
                }
                let facts = PromptFacts {
                    context: held.context.unwrap_or_default().to_string(),
                    connected: held.connected,
                    focus: focus.as_ref().map(|key| focus_label(held.kinds, key)),
                    now: held.now,
                    language: language.clone(),
                };
                let job = AssistantJob::Ask {
                    turn: *turn,
                    text: text.chars().take(MAX_QUESTION_CHARS).collect(),
                    settings,
                    facts,
                };
                if self.jobs.send(job).is_err() {
                    self.refuse(*turn, Code::AssistantNotReady);
                    return;
                }
                self.running = Some(*turn);
            }
            Command::AssistantStop { turn } => {
                let _ = self.jobs.send(AssistantJob::Stop { turn: *turn });
            }
            Command::AssistantClear => {
                let _ = self.jobs.send(AssistantJob::Clear);
            }
            Command::AssistantTest => {
                let refused = match self.settings() {
                    Ok(settings) => self
                        .jobs
                        .send(AssistantJob::Test { settings })
                        .err()
                        .map(|_| Code::AssistantNotReady),
                    Err(code) => Some(code),
                };
                if let Some(code) = refused {
                    self.outbox.push_back(Event::AssistantTested {
                        result: TestResult::Failed {
                            code,
                            params: Params::new(),
                        },
                    });
                }
            }
            _ => {}
        }
    }

    /// Gates 1 and 2: the settings of the preferences, then a key (saved, or kept in
    /// memory for this run).
    fn settings(&self) -> Result<CheckedSettings, Code> {
        let preferences = self
            .preferences
            .as_ref()
            .map(|writer| writer.current().assistant)
            .unwrap_or_default();
        let settings = checked_settings(&preferences)?;
        if !has_key(&preferences, self.key_store.as_ref()) {
            return Err(Code::AssistantNoKey);
        }
        Ok(settings)
    }

    fn refuse(&mut self, turn: AssistantTurn, code: Code) {
        self.outbox.push_back(Event::AssistantTurnEnded {
            turn,
            end: TurnEnd::Failed {
                code,
                params: Params::new(),
            },
        });
    }

    /// Applies one input of the io side.
    pub(crate) fn apply(&mut self, input: AssistantInput, held: &Held<'_>) {
        match input {
            AssistantInput::Started { turn, hidden } => {
                self.outbox
                    .push_back(Event::AssistantStarted { turn, hidden });
            }
            AssistantInput::Text { turn, round, text } => self.push_text(turn, round, &text),
            AssistantInput::Tool {
                turn,
                call,
                read,
                state,
            } => self.outbox.push_back(Event::AssistantTool {
                turn,
                call,
                read,
                state,
            }),
            AssistantInput::Query { query, reply } => {
                let answer = self.answer(query, held);
                let _ = reply.send(answer);
            }
            AssistantInput::Ended { turn, end } => {
                if self.running == Some(turn) {
                    self.running = None;
                }
                self.outbox
                    .push_back(Event::AssistantTurnEnded { turn, end });
            }
            AssistantInput::Tested { result } => {
                self.outbox.push_back(Event::AssistantTested { result });
            }
        }
    }

    /// Appends text, joined to the text of the same round waiting in the outbox.
    fn push_text(&mut self, turn: AssistantTurn, round: u8, text: &str) {
        let text = display_safe(text);
        if text.is_empty() {
            return;
        }
        if let Some(Event::AssistantText {
            turn: last_turn,
            round: last_round,
            text: last,
        }) = self.outbox.back_mut()
            && *last_turn == turn
            && *last_round == round
        {
            last.push_str(&text);
            return;
        }
        self.outbox.push_back(Event::AssistantText {
            turn,
            round,
            text: text.into_owned(),
        });
    }

    fn answer(&mut self, query: HeldQuery, held: &Held<'_>) -> HeldAnswer {
        match query {
            HeldQuery::List(args) => list_objects(held, &args),
            HeldQuery::Resolve {
                kind,
                namespace,
                name,
            } => match resolve_object(held, &kind, namespace, &name) {
                Ok(resolved) => HeldAnswer::Resolved(Box::new(resolved)),
                Err(refusal) => HeldAnswer::Refused(refusal),
            },
            HeldQuery::ScopeEvents { namespace } => scope_events(held, namespace.as_deref()),
            HeldQuery::Why(args) => why(held, &args),
            HeldQuery::Issues => {
                let engine = held.engine;
                issues(engine.issue_list(), engine.state(), held.kinds.kinds())
            }
            HeldQuery::ProposeDelete { turn, call, args } => {
                match propose_delete(held.kinds, &args) {
                    Ok(proposal) => {
                        self.outbox.push_back(Event::AssistantProposal {
                            turn,
                            call,
                            proposal,
                        });
                        HeldAnswer::Proposed {
                            text: PROPOSED_DELETE,
                        }
                    }
                    Err(refusal) => HeldAnswer::Refused(refusal),
                }
            }
            HeldQuery::ProposePortForward { turn, call, args } => {
                match propose_port_forward(held.kinds, &args) {
                    Ok(proposal) => {
                        self.outbox.push_back(Event::AssistantProposal {
                            turn,
                            call,
                            proposal,
                        });
                        HeldAnswer::Proposed {
                            text: PROPOSED_PORT_FORWARD,
                        }
                    }
                    Err(refusal) => HeldAnswer::Refused(refusal),
                }
            }
        }
    }

    /// Sends the waiting events; a full channel keeps the rest for the next tick.
    pub(crate) fn flush(&mut self, generation: Generation, sink: &dyn EventSink) -> bool {
        let mut sent = false;
        while let Some(event) = self.outbox.pop_front() {
            let message = EventMessage {
                generation,
                body: event,
            };
            if let Some(kept) = sink.try_send(message) {
                self.outbox.push_front(kept.body);
                break;
            }
            sent = true;
        }
        sent
    }
}

/// `<Kind> <namespace/name>` of what the user looks at.
fn focus_label(kinds: &KindHost, key: &ObjectKey) -> String {
    let kind = kinds
        .kind_of_key(key)
        .map_or_else(|| key.kind.as_str().to_string(), |kind| kind.name);
    let label = format!(
        "{kind} {}",
        object_label(key.namespace.as_deref(), &key.name)
    );
    display_safe(&label).into_owned()
}

/// The kind a tool names: the kind name (an engine kind first, then the core group),
/// then the plural, then `plural.group`, all case-insensitive.
fn resolve_kind<'a>(kinds: &'a KindHost, text: &str) -> Result<&'a ResourceKind, Refusal> {
    let list = &kinds.kinds().kinds;
    let preference = |kind: &&ResourceKind| {
        (
            matches!(kind.kind, Kind::Resource(_)),
            !kind.group.is_empty(),
        )
    };
    list.iter()
        .filter(|kind| kind.name.eq_ignore_ascii_case(text))
        .min_by_key(preference)
        .or_else(|| {
            list.iter()
                .filter(|kind| kind.plural.eq_ignore_ascii_case(text))
                .min_by_key(preference)
        })
        .or_else(|| {
            list.iter().find(|kind| {
                !kind.group.is_empty()
                    && format!("{}.{}", kind.plural, kind.group).eq_ignore_ascii_case(text)
            })
        })
        .ok_or_else(|| {
            Refusal::new(
                format!(
                    "unknown kind {}; use a kind the cluster serves, for example Pod or Deployment.",
                    kd_core::assistant::tools::shown(text)
                ),
                Code::AssistantInvalidCall,
            )
        })
}

/// The key of an object of `kind` (a cluster-scoped kind ignores the namespace).
fn object_key(
    kind: &ResourceKind,
    namespace: Option<String>,
    name: &str,
) -> Result<ObjectKey, Refusal> {
    if !kind.namespaced {
        return Ok(ObjectKey::cluster(kind.kind, name));
    }
    match namespace {
        Some(namespace) => Ok(ObjectKey::namespaced(kind.kind, &namespace, name)),
        None => Err(Refusal::new(
            format!("namespace is required for {}.", kind.name),
            Code::AssistantInvalidCall,
        )),
    }
}

/// One row of a `list_objects` result.
struct HeldRow {
    key: ObjectKey,
    severity: Severity,
    value: Value,
}

fn list_objects(held: &Held<'_>, args: &ListArgs) -> HeldAnswer {
    let kind = match resolve_kind(held.kinds, &args.kind) {
        Ok(kind) => kind,
        Err(refusal) => return HeldAnswer::Refused(refusal),
    };
    let kind_name = kind.name.clone();
    let Some(mut rows) = held_rows(held, kind) else {
        let text = pretty(&json!({"kind": kind_name, "held": false, "note": NOT_HELD_NOTE}));
        return HeldAnswer::Text {
            text,
            kind_name: Some(kind_name),
        };
    };
    let contains = args.name_contains.as_deref().map(str::to_lowercase);
    let only_failing = args.only_failing.unwrap_or(false);
    rows.retain(|row| {
        args.namespace
            .as_deref()
            .is_none_or(|namespace| row.key.namespace.as_deref() == Some(namespace))
            && contains
                .as_deref()
                .is_none_or(|text| row.key.name.to_lowercase().contains(text))
            && (!only_failing || row.severity >= Severity::Warning)
    });
    rows.sort_by(|left, right| {
        right
            .severity
            .cmp(&left.severity)
            .then_with(|| left.key.namespace.cmp(&right.key.namespace))
            .then_with(|| left.key.name.cmp(&right.key.name))
    });
    let total = rows.len();
    let shown: Vec<Value> = rows
        .into_iter()
        .take(Caps::LIST_ROWS)
        .map(|row| row.value)
        .collect();
    let scope = args.namespace.as_ref().map_or_else(
        || "every namespace held".to_string(),
        |namespace| format!("namespace {namespace}"),
    );
    let text = pretty(&json!({
        "kind": kind_name,
        "held": true,
        "scope": scope,
        "total": total,
        "shown": shown.len(),
        "rows": shown,
    }));
    HeldAnswer::Text {
        text,
        kind_name: Some(kind_name),
    }
}

/// The rows the app holds for `kind`, `None` when it holds none of that kind.
fn held_rows(held: &Held<'_>, kind: &ResourceKind) -> Option<Vec<HeldRow>> {
    let state = held.engine.state();
    let now = held.now;
    let rows = match kind.kind {
        Kind::Pod => held
            .engine
            .pod_table_rows()
            .filter(|row| !row.deleted)
            .map(|row| HeldRow {
                key: row.key.clone(),
                severity: row.severity,
                value: json!({
                    "name": row.key.name,
                    "namespace": row.key.namespace,
                    "ready": format!("{}/{}", row.ready.ready, row.ready.total),
                    "status": row.status,
                    "severity": row.severity,
                    "restarts": row.restarts,
                    "last_restart": row.last_restart_at.map(rfc3339),
                    "node": row.node,
                    "age": age(now, row.created_at),
                }),
            })
            .collect(),
        Kind::ExternalSecret => held
            .engine
            .external_secret_table_rows()
            .filter(|row| !row.deleted)
            .map(|row| HeldRow {
                key: row.key.clone(),
                severity: row.severity,
                value: json!({
                    "name": row.key.name,
                    "namespace": row.key.namespace,
                    // No name: each entry names its own store, and there is no main one.
                    "store": (!row.store.name.is_empty())
                        .then(|| format!("{}/{}", row.store.kind, row.store.name)),
                    "state": row.state,
                    "severity": row.severity,
                    "last_success": row.last_success_at.map(rfc3339),
                    "failing_since": row.failing_since.map(rfc3339),
                }),
            })
            .collect(),
        Kind::Secret => state
            .secrets
            .iter()
            .map(|(key, secret)| keys_row(key, &secret.keys))
            .collect(),
        Kind::ConfigMap => state
            .config_maps
            .iter()
            .map(|(key, config_map)| keys_row(key, &config_map.keys))
            .collect(),
        Kind::SecretStore | Kind::ClusterSecretStore => state
            .secret_stores
            .iter()
            .filter(|(key, _)| key.kind == kind.kind)
            .map(|(key, store)| {
                let severity = if store.is_failing() {
                    Severity::Failing
                } else {
                    Severity::Healthy
                };
                HeldRow {
                    key: key.clone(),
                    severity,
                    value: json!({
                        "name": key.name,
                        "namespace": key.namespace,
                        "provider": store.provider.as_ref().map(Sym::as_str),
                        "severity": severity,
                    }),
                }
            })
            .collect(),
        Kind::Event => state
            .events
            .iter()
            .map(|(key, event)| HeldRow {
                key: key.clone(),
                severity: if event.event_type == EventType::Warning {
                    Severity::Warning
                } else {
                    Severity::Healthy
                },
                value: json!({
                    "namespace": key.namespace,
                    "object": format!(
                        "{} {}",
                        event.involved.kind,
                        object_label(
                            event.involved.namespace.as_ref().map(Sym::as_str),
                            event.involved.name.as_str(),
                        )
                    ),
                    "type": event_type_name(&event.event_type),
                    "reason": event.reason.as_ref().map(Sym::as_str),
                    "count": event.count,
                    "last_seen": event.last_at.or(event.first_at).map(rfc3339),
                    "message": event.message.as_ref().map(|message| message.as_str()),
                }),
            })
            .collect(),
        Kind::Owner => return None,
        Kind::Resource(id) => return generic_rows(held.kinds, id),
    };
    Some(rows)
}

/// A Secret or ConfigMap row: its name and key names (never a value).
fn keys_row(key: &ObjectKey, keys: &KeyNames) -> HeldRow {
    HeldRow {
        key: key.clone(),
        severity: Severity::Unknown,
        value: json!({
            "name": key.name,
            "namespace": key.namespace,
            "keys": key_names(keys),
        }),
    }
}

fn key_names(keys: &KeyNames) -> Value {
    match keys {
        KeyNames::Known(names) => names.iter().map(|name| json!(name.as_str())).collect(),
        KeyNames::Unknown => json!("unknown"),
    }
}

/// The rows of the running tables of a generic kind (a row in two tables counts once).
fn generic_rows(kinds: &KindHost, id: ResourceId) -> Option<Vec<HeldRow>> {
    if !kinds.holds_kind(id) {
        return None;
    }
    let mut seen = BTreeSet::new();
    let rows = kinds
        .held_rows()
        .filter(|(_, row)| {
            row.key.kind == Kind::Resource(id) && !row.deleted && seen.insert(row.key.clone())
        })
        .map(|(columns, row)| {
            let mut value = Map::new();
            value.insert("name".to_string(), json!(row.key.name));
            value.insert("namespace".to_string(), json!(row.key.namespace));
            for (column, cell) in columns.iter().zip(&row.cells) {
                value
                    .entry(column.name.clone())
                    .or_insert_with(|| cell_value(cell));
            }
            value.insert("severity".to_string(), json!(row.severity));
            HeldRow {
                key: row.key.clone(),
                severity: row.severity,
                value: Value::Object(value),
            }
        })
        .collect();
    Some(rows)
}

fn cell_value(cell: &CellValue) -> Value {
    match cell {
        CellValue::Empty => Value::Null,
        CellValue::Text(text) => json!(text),
        CellValue::Integer(value) => json!(value),
        CellValue::Number(value) => json!(value),
        CellValue::Bool(value) => json!(value),
        CellValue::Date(at) => json!(rfc3339(*at)),
    }
}

/// The age of `at` at `now`, like kubectl (`45s`, `12m`, `5h`, `3d`).
fn age(now: UnixMillis, at: UnixMillis) -> String {
    let seconds = now.saturating_sub(at).max(0) / 1_000;
    match seconds {
        0..120 => format!("{seconds}s"),
        120..7_200 => format!("{}m", seconds / 60),
        7_200..172_800 => format!("{}h", seconds / 3_600),
        _ => format!("{}d", seconds / 86_400),
    }
}

fn event_type_name(event_type: &EventType) -> &str {
    match event_type {
        EventType::Normal => "Normal",
        EventType::Warning => "Warning",
        EventType::Other(other) => other.as_str(),
    }
}

/// The namespace of an event: the one of its object, else its own.
fn event_namespace(event: &EventCompact) -> Option<&str> {
    event
        .involved
        .namespace
        .as_ref()
        .or(event.meta.namespace.as_ref())
        .map(Sym::as_str)
}

fn held_event_line(event: &EventCompact) -> String {
    let object = object_label(
        event.involved.namespace.as_ref().map(Sym::as_str),
        event.involved.name.as_str(),
    );
    EventLine {
        at: event.last_at.or(event.first_at),
        event_type: event_type_name(&event.event_type),
        reason: event.reason.as_ref().map_or("", Sym::as_str),
        kind: event.involved.kind.as_str(),
        object: &object,
        count: event.count,
        message: event
            .message
            .as_ref()
            .map_or("", |message| message.as_str()),
    }
    .text()
}

/// The line of an event read from the cluster (`get_events` of one object).
pub(crate) fn detail_event_line(
    event: &kd_api::detail::DetailEvent,
    kind_name: &str,
    object: &str,
) -> String {
    let event_type = match &event.event_type {
        DetailEventType::Normal => "Normal",
        DetailEventType::Warning => "Warning",
        DetailEventType::Other(other) => other.as_str(),
    };
    EventLine {
        at: event.last_at.or(event.first_at),
        event_type,
        reason: event.reason.as_deref().unwrap_or_default(),
        kind: kind_name,
        object,
        count: event.count,
        message: event.message.as_deref().unwrap_or_default(),
    }
    .text()
}

fn scope_events(held: &Held<'_>, namespace: Option<&str>) -> HeldAnswer {
    let mut events: Vec<&EventCompact> = held
        .engine
        .state()
        .events
        .values()
        .filter(|event| {
            event.event_type == EventType::Warning
                && namespace.is_none_or(|namespace| event_namespace(event) == Some(namespace))
        })
        .collect();
    let state = held.engine.state();
    if events.is_empty() && state.events_refused(namespace) {
        return HeldAnswer::Refused(Refusal::events(namespace));
    }
    events.sort_by(|first, second| first.newest_first(second));
    let scope = namespace.map_or_else(
        || "the whole context".to_string(),
        |namespace| format!("namespace {namespace}"),
    );
    let lines: Vec<String> = events
        .iter()
        .take(Caps::SCOPE_EVENTS)
        .map(|event| held_event_line(event))
        .collect();
    let text = if lines.is_empty() && state.awaits_events() {
        "The app has not read the events yet.".to_string()
    } else if lines.is_empty() && state.events_failed() {
        "The app could not read the events.".to_string()
    } else if lines.is_empty() {
        format!("No Warning event held for {scope}.")
    } else {
        format!(
            "Warning events held for {scope}, newest first ({} of {}):\n{}",
            lines.len(),
            events.len(),
            lines.join("\n")
        )
    };
    HeldAnswer::Text {
        text,
        kind_name: None,
    }
}

fn why(held: &Held<'_>, args: &WhyArgs) -> HeldAnswer {
    let (kind, kind_name) = match args.kind {
        WhyKind::Pod => (Kind::Pod, "Pod"),
        WhyKind::ExternalSecret => (Kind::ExternalSecret, "ExternalSecret"),
    };
    let key = ObjectKey::namespaced(kind, &args.namespace, &args.name);
    let state = held.engine.state();
    if !state.contains(&key) {
        return HeldAnswer::Refused(Refusal::absent(kind_name, &key));
    }
    let document = compute_chain(state, &key, held.now);
    let text = Catalog::english_utc().chain_markdown(&document, held.context, held.now);
    HeldAnswer::Text {
        text,
        kind_name: None,
    }
}

/// The kinds the list of the issues says nothing of, by their names alone.
fn not_read(list: &IssueList, state: &State, kinds: &KindList) -> Map<String, Value> {
    // Until its discovery nobody knows what the cluster serves.
    let is_discovered = kinds.discovered_at.is_some() || kinds.failure.is_some();
    let not_yet = list.unanswered.iter().copied();
    let not_yet = not_yet.filter(|source| !is_discovered || source.is_served(kinds));
    let mut not_read = Map::new();
    for (why, sources, events) in [
        (
            "refused_403",
            list.unreadable.clone(),
            state.events_refused(None),
        ),
        ("failed", list.failed.clone(), state.events_failed()),
        ("not_read_yet", not_yet.collect(), state.awaits_events()),
    ] {
        let mut names: Vec<Value> = sources.iter().map(|source| json!(source)).collect();
        if events {
            names.push(json!("events"));
        }
        if !names.is_empty() {
            not_read.insert(why.to_string(), Value::Array(names));
        }
    }
    not_read
}

/// The open issues: what fails and since when, and the kinds that were not read. The numbers of
/// an issue ([`kd_api::issues::IssueFacts`]) stay in the app.
pub(crate) fn issues(list: &IssueList, state: &State, kinds: &KindList) -> HeldAnswer {
    let items: Vec<Value> = list
        .open
        .iter()
        .take(Caps::ISSUES)
        .map(|issue| {
            json!({
                "severity": issue.severity,
                "reason": issue.reason,
                "object": format!(
                    "{} {}",
                    issue.cause.kind,
                    object_label(issue.cause.key.namespace.as_deref(), &issue.cause.key.name)
                ),
                "cause": {"state": issue.cause.state, "message": issue.cause.message},
                "since": issue.since.map(rfc3339),
                "affected": issue.affected.count,
                "warnings": issue.warnings,
            })
        })
        .collect();
    let mut answer = Map::from_iter([("open".to_string(), Value::Array(items))]);
    let not_read = not_read(list, state, kinds);
    if !not_read.is_empty() {
        answer.insert("not_read".to_string(), Value::Object(not_read));
    }
    HeldAnswer::Text {
        text: pretty(&Value::Object(answer)),
        kind_name: None,
    }
}

fn resolve_object(
    held: &Held<'_>,
    kind: &str,
    namespace: Option<String>,
    name: &str,
) -> Result<ResolvedObject, Refusal> {
    let resource = resolve_kind(held.kinds, kind)?;
    let key = object_key(resource, namespace, name)?;
    let state = held.engine.state();
    let uid = held
        .kinds
        .detail_object(&key)
        .and_then(|object| object.pointer("/metadata/uid"))
        .and_then(Value::as_str)
        .filter(|uid| !uid.is_empty())
        .map(str::to_string)
        .or_else(|| {
            state
                .meta(&key)
                .filter(|meta| meta.uid != Uid::NIL)
                .map(|meta| meta.uid.to_string())
        })
        .or_else(|| {
            held.kinds
                .held_rows()
                .map(|(_, row)| row)
                .find(|row| row.key == key)
                .and_then(|row| row.uid.clone())
                .filter(|uid| !uid.is_empty())
        });
    let keys_line = (resource.is_secret() || key.kind == Kind::Secret).then(|| {
        match state.secrets.get(&key).map(|secret| &secret.keys) {
            Some(KeyNames::Known(keys)) if keys.is_empty() => "# keys: none".to_string(),
            Some(KeyNames::Known(keys)) => format!(
                "# keys: {}",
                keys.iter().map(Sym::as_str).collect::<Vec<_>>().join(", ")
            ),
            _ => "# keys: unknown".to_string(),
        }
    });
    let log_container = state.pods.get(&key).and_then(|pod| {
        let views = container_views(pod);
        default_log_container(&views).or_else(|| views.first().map(|view| view.name.clone()))
    });
    let mut events: Vec<&EventCompact> = state
        .events
        .values()
        .filter(|event| {
            event.involved.kind.as_str() == resource.name
                && event.involved.name.as_str() == key.name
                && event.involved.namespace.as_ref().map(Sym::as_str) == key.namespace.as_deref()
        })
        .collect();
    events.sort_by(|first, second| first.newest_first(second));
    let held_events = events
        .into_iter()
        .take(Caps::SCOPE_EVENTS)
        .map(held_event_line)
        .collect();
    Ok(ResolvedObject {
        kind_name: resource.name.clone(),
        resource: resource.clone(),
        key,
        uid,
        keys_line,
        log_container,
        held_events,
    })
}

fn propose_delete(kinds: &KindHost, args: &ProposeDeleteArgs) -> Result<Proposal, Refusal> {
    let kind = resolve_kind(kinds, &args.kind)?;
    let object = object_key(kind, args.namespace.clone(), &args.name)?;
    Ok(Proposal::Delete {
        object,
        kind_name: kind.name.clone(),
        reason: clean_message(&args.reason),
    })
}

fn propose_port_forward(
    kinds: &KindHost,
    args: &ProposePortForwardArgs,
) -> Result<Proposal, Refusal> {
    let kind = resolve_kind(kinds, &args.kind)?;
    if ForwardKind::of(kind.kind).is_none() {
        return Err(Refusal::new(
            "a port-forward targets a Pod, Service, Deployment or StatefulSet.",
            Code::AssistantInvalidCall,
        ));
    }
    let object = object_key(kind, Some(args.namespace.clone()), &args.name)?;
    Ok(Proposal::PortForward {
        object,
        kind_name: kind.name.clone(),
        remote_port: args.remote_port,
        local_port: args.local_port,
        reason: clean_message(&args.reason),
    })
}

fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_default()
}
