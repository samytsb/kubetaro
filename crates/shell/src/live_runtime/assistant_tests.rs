//! The cluster assistant of the live host over an in-process fake cluster
//! (`FakeApiServer`, the real auth layer, the real I/O thread). The same fake serves the
//! cluster routes and a fake OpenAI-compatible server (`POST /v1/chat/completions`, three
//! streamed answers): no network, no real model, no Keychain (`MemoryKeyStore`).
//!
//! - A question reads a Secret (metadata only) and the logs of a crash-looping Pod,
//!   proposes a delete, then answers: the events come in order, every LLM request carries
//!   the key as its bearer and never a witness value, nothing but GETs reach the cluster,
//!   no protected action nor port-forward starts or is even asked for, one log line per
//!   question and none holds the key, the URL, the question or a witness.
//! - No code of the assistant (kd-shell, kd-core) names a protected or port-forward
//!   command: it can only propose; nor a type or function that holds the values of a
//!   Secret or its full YAML, nor does what it reads (`Held`).
//! - After the UI showed the values and the YAML of a Secret (one the engine holds, and
//!   one of the generic Secrets page), every read tool runs (the "Why?" of a Pod and the
//!   issues through that Secret too) and no request to the model, log line, stored
//!   byte, diagnostic report or event `Debug` holds a value; the witnesses are shaped so
//!   that the heuristic redaction would let them through, so only the barrier keeps
//!   them out. A proxy that answers the assistant's metadata read with the full Secret
//!   is refused.
//! - Without a saved key, a question ends at once with `assistant.no_key` and no request.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use http::Method;
use kd_api::assistant::{AssistantTurn, Proposal, ToolRead, ToolState, TurnEnd};
use kd_api::codes::param;
use kd_api::{Code, Command, Event, EventMessage, Generation, Kind, ObjectKey};
use kd_core::decode_meta::{METADATA_KIND, METADATA_OBJECT_MEDIA_TYPE};
use kd_core::live::fake::{FakeResponse, RouteMatch};
use serde_json::json;

use super::protected_tests::{CAPTURING, capture_turn, captured_logs};
use super::tests::{
    Fixture, STEP, fake_server, list_body, pods_cluster, serve, serve_events, start_live, wait_live,
};
use crate::app_key_store::AppKeyStore;
use crate::assistant::{
    ApiKey, ApiKeyStore, AssistantPrefs, KeyPlace, KeyStoreError, MemoryKeyStore,
    UnavailableKeyStore,
};
use crate::generation_of;
use crate::live::LiveHost;
use crate::settings::PreferencesWriter;

/// The API key of the assistant: only ever the bearer of the LLM requests.
const KEY: &str = "kd-witness-llm-key";

/// The base URL of the assistant (nothing listens there: the fake answers in-process).
const BASE_URL: &str = "http://127.0.0.1:9/v1";

/// The value the Secret holds (in its body and its last-applied annotation).
const SECRET_WITNESS: &str = "kd-witness-assistant-secret";

/// The question, never in a log line.
const QUESTION: &str = "Why does the api Pod keep restarting?";

/// The path of the fake LLM.
const CHAT_PATH: &str = "/v1/chat/completions";

/// The three pieces of the final answer.
const ANSWER: [&str; 3] = [
    "The Pod `api` ",
    "crashes at start: its database login fails.",
    " Deleting it lets its ReplicaSet start a fresh one.",
];

/// A token the logs print (`ghp_` and 36 characters).
fn token_witness() -> String {
    format!("ghp_{}", "c3".repeat(18))
}

/// A LiteLLM virtual key the logs print under a plain `key=` (`sk-` and 22 base64url
/// characters).
const LITELLM_WITNESS: &str = "sk-Zx81kQ_3vLmP0aB7cD9eFg";

fn send(host: &LiveHost, command: Command) {
    let generation: Generation = generation_of(&host.pods().load());
    host.send(generation, command).expect("command sent");
}

/// Reads events until one matches `wanted`; keeps every event read in `seen`.
fn next_matching(
    host: &LiveHost,
    seen: &mut Vec<EventMessage>,
    wanted: impl Fn(&Event) -> bool,
) -> Event {
    let events = host.events();
    let deadline = Instant::now() + STEP;
    while Instant::now() < deadline {
        if let Some(message) = events.recv_timeout(Duration::from_millis(50)) {
            let found = wanted(&message.body).then(|| message.body.clone());
            seen.push(message);
            if let Some(event) = found {
                return event;
            }
        }
    }
    panic!("timed out after {} events", seen.len());
}

fn ended(turn: AssistantTurn) -> impl Fn(&Event) -> bool {
    move |event| matches!(event, Event::AssistantTurnEnded { turn: ended, .. } if *ended == turn)
}

/// The assistant events of `seen`, in order.
fn assistant_events(seen: &[EventMessage]) -> Vec<Event> {
    seen.iter()
        .map(|message| message.body.clone())
        .filter(|event| {
            matches!(
                event,
                Event::AssistantStarted { .. }
                    | Event::AssistantText { .. }
                    | Event::AssistantTool { .. }
                    | Event::AssistantProposal { .. }
                    | Event::AssistantTurnEnded { .. }
                    | Event::AssistantTested { .. }
            )
        })
        .collect()
}

/// One SSE event holding `payload`.
fn sse(payload: &serde_json::Value) -> String {
    format!("data: {payload}\n\n")
}

fn tool_call(index: u32, id: &str, name: &str, arguments: &str) -> serde_json::Value {
    json!({"choices": [{"index": 0, "delta": {"tool_calls": [{
        "index": index,
        "id": id,
        "type": "function",
        "function": {"name": name, "arguments": arguments},
    }]}}]})
}

fn finish(reason: &str) -> serde_json::Value {
    json!({"choices": [{"index": 0, "delta": {}, "finish_reason": reason}]})
}

fn streamed(chunks: Vec<String>) -> FakeResponse {
    chunks.into_iter().fold(
        FakeResponse::status(200).content_type("text/event-stream"),
        |response, chunk| response.chunk(chunk),
    )
}

/// Round 1 reads the Secret and the logs, round 2 proposes a delete, round 3 answers.
fn serve_the_model(server: &kd_core::live::fake::FakeApiServer) {
    let round_1 = [
        sse(&tool_call(
            0,
            "call_secret",
            "get_object",
            r#"{"kind":"Secret","namespace":"payments","name":"db"}"#,
        )),
        sse(&tool_call(
            1,
            "call_logs",
            "get_pod_logs",
            r#"{"namespace":"payments","pod":"api"}"#,
        )),
        sse(&finish("tool_calls")),
        "data: [DONE]\n\n".to_string(),
    ]
    .concat();
    // Split mid-line, as a network would.
    let (head, tail) = round_1.split_at(70);
    server.on(
        RouteMatch::post(CHAT_PATH),
        streamed(vec![head.to_string(), tail.to_string()]),
    );
    server.on(
        RouteMatch::post(CHAT_PATH),
        streamed(vec![
            sse(&tool_call(
                0,
                "call_delete",
                "propose_delete",
                r#"{"kind":"Pod","namespace":"payments","name":"api","reason":"stuck"}"#,
            )),
            sse(&finish("tool_calls")),
            "data: [DONE]\n\n".to_string(),
        ]),
    );
    let mut answer: Vec<String> = ANSWER
        .iter()
        .map(|piece| sse(&json!({"choices": [{"index": 0, "delta": {"content": piece}}]})))
        .collect();
    answer.push(sse(&finish("stop")));
    answer.push("data: [DONE]\n\n".to_string());
    server.on(RouteMatch::post(CHAT_PATH), streamed(answer));
}

fn crashing_pod() -> serde_json::Value {
    json!({
        "apiVersion": "v1",
        "kind": "Pod",
        "metadata": {
            "name": "api",
            "namespace": "payments",
            "uid": "6f1c8a2e-3b4d-4e5f-8a9b-0c1d2e3f4a5b",
            "creationTimestamp": "2026-12-07T08:00:00Z",
            "ownerReferences": [{
                "apiVersion": "apps/v1",
                "kind": "ReplicaSet",
                "name": "api-7d9f8b6c5",
                "uid": "7a2d9b3f-4c5e-4f60-9b0c-1d2e3f4a5b6c",
                "controller": true,
            }],
        },
        "spec": {
            "nodeName": "node-a",
            "containers": [{"name": "app", "image": "ghcr.io/org/app:1.2.3"}],
        },
        "status": {
            "phase": "Running",
            "conditions": [{"type": "Ready", "status": "False"}],
            "containerStatuses": [{
                "name": "app",
                "ready": false,
                "restartCount": 7,
                "image": "ghcr.io/org/app:1.2.3",
                "imageID": "",
                "state": {"waiting": {
                    "reason": "CrashLoopBackOff",
                    "message": "back-off 5m0s restarting failed container=app",
                }},
                "lastState": {"terminated": {
                    "exitCode": 1,
                    "reason": "Error",
                    "startedAt": "2026-12-07T08:10:00Z",
                    "finishedAt": "2026-12-07T08:10:02Z",
                }},
            }],
        },
    })
}

fn preferences(fixture: &Fixture, key_saved: bool) -> PreferencesWriter {
    let writer = PreferencesWriter::new(fixture.root().join("preferences.toml"));
    set_key_saved(&writer, key_saved);
    writer
}

fn set_key_saved(writer: &PreferencesWriter, key_saved: bool) {
    let written = writer.set_assistant(AssistantPrefs {
        base_url: Some(BASE_URL.to_string()),
        model: Some("fake-model".to_string()),
        key_saved,
    });
    if let Some(thread) = written {
        thread.join().expect("preferences written");
    }
}

/// The code of the assistant never names a protected or port-forward command: it can
/// only produce [`Event::AssistantProposal`], so it can neither ask for a popup nor
/// confirm one (rule C5; the UI card sends the request, the user presses the button).
/// Nor can it prepare or send an edit (`ReviewEdit`, its draft, its `PATCH`), a scale,
/// a restart, a cordon or a suspend (their `PATCH`), a trigger (its Job `POST`) or a
/// drain (its kubectl script in a terminal).
#[test]
fn no_assistant_code_asks_for_or_confirms_an_action() {
    let sources = [
        ("shell/src/assistant.rs", include_str!("../assistant.rs")),
        (
            "shell/src/assistant_host.rs",
            include_str!("../assistant_host.rs"),
        ),
        (
            "shell/src/live_runtime/assistant_io.rs",
            include_str!("assistant_io.rs"),
        ),
        (
            "core/src/assistant/mod.rs",
            include_str!("../../../core/src/assistant/mod.rs"),
        ),
        (
            "core/src/assistant/tools.rs",
            include_str!("../../../core/src/assistant/tools.rs"),
        ),
        (
            "core/src/assistant/client.rs",
            include_str!("../../../core/src/assistant/client.rs"),
        ),
        (
            "core/src/assistant/wire.rs",
            include_str!("../../../core/src/assistant/wire.rs"),
        ),
    ];
    for (file, source) in sources {
        for command in [
            "RequestProtectedAction",
            "ConfirmProtectedAction",
            "OpenShell",
            // A container added to a Pod, to open a shell in it.
            "OpenDebugShell",
            "debug_container",
            "debug_shell",
            "Lifeline",
            "ReviewEdit",
            "ReviewCreate",
            "ConfirmCreate",
            "send_create",
            "EditDraft",
            "send_edit",
            "send_workload",
            "WorkloadChange",
            "send_trigger",
            "TriggerRequest",
            "run_drain",
            "drain_script",
            "RequestPortForward",
            "ConfirmPortForward",
            "ProtectedHost",
            "PortForwardHost",
            // The files of a container: a mounted Secret can be one of them.
            "SendFile",
            "FileSending",
            "PodFiles",
            "FilesTask",
            "pod_files",
            "file_copies",
            // The change of a Helm release: its values hold passwords, and so can what
            // `helm` says of them.
            "UpgradeRelease",
            "RollBackRelease",
            "ReleaseChanging",
            "ReleaseChanges",
            "ReleaseOperation",
            "ChangeReview",
            "HelmTask",
            "helm_change",
            "helm_io",
            "release_changes",
        ] {
            assert!(!source.contains(command), "{file} names {command}");
        }
    }
}

/// The sources of a folder of this workspace, by file name (recursive).
fn sources_of(folder: &str) -> Vec<(String, String)> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut folders = vec![root.join(folder)];
    let mut sources = Vec::new();
    while let Some(folder) = folders.pop() {
        let entries = std::fs::read_dir(&folder).expect("a source folder");
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                let text = std::fs::read_to_string(&path).expect("a source file");
                sources.push((path.display().to_string(), text));
            }
        }
    }
    assert!(!sources.is_empty(), "{folder} holds no source");
    sources
}

/// No code of the assistant, nor what it reads ([`crate::assistant_host::Held`]: the
/// engine, its state and store, the generic browser), names a type or a function that
/// holds the values of a Secret or its full YAML: the assistant cannot reach what the
/// UI shows ("Afficher les valeurs", the YAML tab). Every file of each folder is read,
/// so a new file cannot slip past.
#[test]
fn no_assistant_code_names_a_secret_value_path() {
    let mut assistant = vec![
        (
            "shell/src/assistant.rs".to_string(),
            include_str!("../assistant.rs").to_string(),
        ),
        (
            "shell/src/assistant_host.rs".to_string(),
            include_str!("../assistant_host.rs").to_string(),
        ),
        (
            "shell/src/live_runtime/assistant_io.rs".to_string(),
            include_str!("assistant_io.rs").to_string(),
        ),
    ];
    let core_assistant = sources_of("core/src/assistant");
    for file in [
        "mod.rs",
        "client.rs",
        "prompt.rs",
        "redact.rs",
        "sse.rs",
        "tools.rs",
        "wire.rs",
    ] {
        assert!(
            core_assistant
                .iter()
                .any(|(path, _)| path.ends_with(&format!("assistant/{file}"))),
            "core/src/assistant/{file}"
        );
    }
    assistant.extend(core_assistant);
    for (file, source) in &assistant {
        // `YamlText` too: the assistant renders its own YAML with `object_yaml` and
        // keeps only its `as_str()`; it never holds the text of the tab.
        for needle in [
            "secret_values",
            "SecretValue",
            "RevealedValue",
            "read_secret_values",
            "read_secret_yaml",
            "yaml_tab_from_json",
            "yaml_tab_with_base",
            "EditBase",
            "plan_edit",
            "kd_core::edit",
            "DetailHost",
            "DetailInput",
            "YamlReady",
            "YamlOutcome",
            "YamlText",
            "ReleaseContent",
            "ReleaseShown",
            "ContentOutcome",
            "read_content",
            "helm_content::",
        ] {
            assert!(!source.contains(needle), "{file} names {needle}");
        }
    }
    // What `Held` reaches: the generic browser (every file of its folder), the engine,
    // its state and its store.
    let mut held = sources_of("shell/src/kinds");
    for folder in ["core/src/engine", "core/src/model", "core/src/store"] {
        held.extend(sources_of(folder));
    }
    for (file, source) in &held {
        for needle in [
            "RevealedValue",
            "SecretValue",
            "secret_values",
            "YamlText",
            "YamlReady",
            "EditBase",
            "yaml_tab_with_base",
            "ReleaseContent",
            "ReleaseShown",
            "ContentOutcome",
            "read_content",
            "helm_content::",
        ] {
            assert!(!source.contains(needle), "{file} names {needle}");
        }
    }
    // `Held` itself: the engine, the generic browser, the context, the connection and
    // the clock, nothing more. Every field counts, whatever its visibility.
    let host = include_str!("../assistant_host.rs");
    let start = host
        .find("pub(crate) struct Held<'a> {")
        .expect("the struct Held");
    let body = &host[start..];
    let body = &body[body.find('{').expect("its start") + 1..];
    let body = &body[..body.find("\n}").expect("its end")];
    let fields: Vec<&str> = body
        .lines()
        .map(str::trim)
        .filter(|line| {
            !line.is_empty()
                && !line.starts_with("///")
                && !line.starts_with("//")
                && !line.starts_with("#[")
        })
        .map(|line| {
            let line = match line.strip_prefix("pub(") {
                Some(rest) => rest.split_once(')').map_or(rest, |(_, field)| field),
                None => line.strip_prefix("pub ").unwrap_or(line),
            };
            let name = line.split(':').next().unwrap_or_default().trim();
            assert!(
                !name.is_empty()
                    && name
                        .chars()
                        .all(|character| character.is_ascii_alphanumeric() || character == '_'),
                "a line of Held that is not a field: {line}"
            );
            name
        })
        .collect();
    assert_eq!(fields, ["engine", "kinds", "context", "connected", "now"]);
}

/// Nor what the Prometheus of the cluster kept of the CPU and memory (M1): the numbers are
/// for the charts only.
#[test]
fn no_assistant_code_names_the_past_of_the_usage() {
    let mut sources = sources_of("core/src/assistant");
    for folder in [
        "shell/src/kinds",
        "core/src/engine",
        "core/src/model",
        "core/src/store",
    ] {
        sources.extend(sources_of(folder));
    }
    for (file, source) in [
        ("assistant.rs", include_str!("../assistant.rs")),
        ("assistant_host.rs", include_str!("../assistant_host.rs")),
        ("assistant_io.rs", include_str!("assistant_io.rs")),
    ] {
        sources.push((file.to_string(), source.to_string()));
    }
    for (file, source) in &sources {
        for needle in [
            "usage_history",
            "UsageHistory",
            "HistoryPoint",
            // How full the volumes are: only the list on screen has it
            // (`the_rows_the_assistant_reads_hold_no_volume`).
            "volume_usage",
            "VolumeUse",
            "VolumeMeter",
            "row.volume",
            // The numbers of a volume nearly full stay in the facts of its issue
            // (`the_assistant_is_told_that_a_volume_is_nearly_full_and_not_how_much`).
            "VolumeFill",
            "facts.volume",
            "access_rights",
            "AccessReport",
            "SizingReport",
            "WorkloadSizing",
            "kd_core::upgrade",
            "UpgradeReport",
            "kd_core::talk",
            "TalkReport",
            "kd_core::compare",
            "CompareReport",
        ] {
            assert!(!source.contains(needle), "{file} names {needle}");
        }
    }
}

#[test]
fn a_question_reads_proposes_and_answers_without_leaking() {
    let _turn = capture_turn();
    let logs = captured_logs();
    let logged_before = logs.lock().map(|buffer| buffer.len()).unwrap_or_default();
    CAPTURING.store(true, Ordering::SeqCst);

    let fixture = Fixture::new();
    let pod_key = ObjectKey::namespaced(Kind::Pod, "payments", "api");
    let server = pods_cluster("dev", &[crashing_pod()]);
    // The Secret in metadata form; a careless server also sends its data.
    let secret = json!({
        "kind": METADATA_KIND,
        "apiVersion": "meta.k8s.io/v1",
        "metadata": {
            "name": "db",
            "namespace": "payments",
            "uid": "8b3e0c4a-5d6f-4a71-8c1d-2e3f4a5b6c7d",
            "annotations": {
                "kubectl.kubernetes.io/last-applied-configuration":
                    format!("{{\"data\":{{\"password\":\"{SECRET_WITNESS}\"}}}}"),
            },
        },
        "data": {"password": SECRET_WITNESS},
        "stringData": {"password": SECRET_WITNESS},
    });
    server.always(
        RouteMatch::get("/api/v1/namespaces/payments/secrets/db"),
        FakeResponse::json(200, &secret.to_string()).content_type(METADATA_OBJECT_MEDIA_TYPE),
    );
    let token = token_witness();
    server.always(
        RouteMatch::get("/api/v1/namespaces/payments/pods/api/log").query("tailLines", "100"),
        FakeResponse::status(200)
            .content_type("text/plain")
            .chunk(format!(
                "2026-12-07T08:10:00.100Z starting payments api\n\
             2026-12-07T08:10:01.200Z cloned the config with {token}\n\
             2026-12-07T08:10:01.250Z INFO calling proxy with key={LITELLM_WITNESS}\n\
             2026-12-07T08:10:02.300Z db login password=hunter2 failed\n"
            )),
    );
    serve_the_model(&server);

    let writer = preferences(&fixture, true);
    let mut config = fixture.config(Some("token-context"));
    config.preferences = Some(writer.clone());
    config.key_store = Arc::new(MemoryKeyStore::holding(
        ApiKey::new(KEY).expect("a valid key"),
    ));
    let host = start_live(config, &server);
    wait_live(&host, |status| status.object_count(Kind::Pod) == 1);
    let mut seen: Vec<EventMessage> = Vec::new();

    let turn = AssistantTurn(1);
    send(
        &host,
        Command::AssistantAsk {
            turn,
            text: QUESTION.to_string(),
            focus: Some(pod_key.clone()),
            language: "en".to_string(),
        },
    );
    let end = next_matching(&host, &mut seen, ended(turn));
    assert_eq!(
        end,
        Event::AssistantTurnEnded {
            turn,
            end: TurnEnd::Done
        },
        "{:?}",
        assistant_events(&seen)
    );

    // The events, in order.
    let events = assistant_events(&seen);
    assert_eq!(
        events.first(),
        Some(&Event::AssistantStarted { turn, hidden: 0 })
    );
    let tools: Vec<(u16, ToolRead, ToolState)> = events
        .iter()
        .filter_map(|event| match event {
            Event::AssistantTool {
                call, read, state, ..
            } => Some((call.0, read.clone(), state.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(tools.len(), 4, "{tools:?}");
    let secret_read = ToolRead::Object {
        kind: "Secret".to_string(),
        namespace: Some("payments".to_string()),
        name: "db".to_string(),
    };
    assert_eq!(tools[0], (0, secret_read.clone(), ToolState::Running));
    assert_eq!((tools[1].0, &tools[1].1), (0, &secret_read));
    assert!(matches!(tools[1].2, ToolState::Done { .. }), "{tools:?}");
    assert!(
        matches!(tools[2], (1, ToolRead::Logs { .. }, ToolState::Running)),
        "{tools:?}"
    );
    assert_eq!(
        (tools[3].0, &tools[3].1),
        (
            1,
            &ToolRead::Logs {
                namespace: "payments".to_string(),
                pod: "api".to_string(),
                container: "app".to_string(),
                lines: 100,
                previous: false,
            }
        )
    );
    let ToolState::Done { hidden, chars } = tools[3].2 else {
        panic!("{tools:?}");
    };
    assert!(hidden >= 3 && chars > 0, "{tools:?}");
    let proposals: Vec<&Event> = events
        .iter()
        .filter(|event| matches!(event, Event::AssistantProposal { .. }))
        .collect();
    assert_eq!(
        proposals,
        vec![&Event::AssistantProposal {
            turn,
            call: kd_api::assistant::ToolCallId(2),
            proposal: Proposal::Delete {
                object: pod_key.clone(),
                kind_name: "Pod".to_string(),
                reason: "stuck".to_string(),
            },
        }]
    );
    let text: String = events
        .iter()
        .filter_map(|event| match event {
            Event::AssistantText { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(text, ANSWER.concat());
    assert_eq!(events.last(), Some(&end));

    // Every LLM request: the key as bearer, never a witness value.
    let requests = server.requests();
    let llm: Vec<_> = requests
        .iter()
        .filter(|request| request.path == CHAT_PATH)
        .collect();
    assert_eq!(llm.len(), 3);
    for request in &llm {
        assert_eq!(request.method, Method::POST);
        assert!(request.bearer_is(KEY), "{:?}", request.headers.keys());
        let body = String::from_utf8_lossy(&request.body);
        for witness in [
            SECRET_WITNESS,
            token.as_str(),
            "hunter2",
            LITELLM_WITNESS,
            KEY,
        ] {
            assert!(!body.contains(witness), "{witness} sent to the model");
        }
    }
    assert!(String::from_utf8_lossy(&llm[1].body).contains("[REDACTED]"));
    // Only GETs reach the cluster (the identity and access reviews of the connection
    // are POSTs by design); the key never goes there.
    for request in requests.iter().filter(|request| request.path != CHAT_PATH) {
        let review = request.method == Method::POST && request.path.contains("selfsubject");
        assert!(
            request.method == Method::GET || review,
            "{} {}",
            request.method,
            request.path
        );
        assert!(!request.bearer_is(KEY), "the key went to {}", request.path);
    }
    // Nothing protected starts, nor is even asked for: no popup, no refusal, no answer
    // of a confirmed action. The card is only a proposal; the user opens the popup.
    assert!(
        !seen.iter().any(|message| matches!(
            message.body,
            Event::ConfirmationRequired { .. }
                | Event::ConfirmationRejected { .. }
                | Event::ActionUnavailable { .. }
                | Event::DeleteRequested { .. }
                | Event::DeleteFailed { .. }
                | Event::SecretValuesShown { .. }
                | Event::SecretValuesFailed { .. }
                | Event::ShellOpened { .. }
                | Event::ExecLaunched { .. }
                | Event::ExecCopied { .. }
                | Event::ExecFailed { .. }
                | Event::FileSending { .. }
                | Event::ReleaseChanging { .. }
                | Event::PortForwardConfirmation { .. }
                | Event::PortForwardStarted { .. }
        )),
        "{seen:?}"
    );
    assert!(host.status().forwards.is_empty());

    // Without a saved key: refused at once, no request.
    set_key_saved(&writer, false);
    let second = AssistantTurn(2);
    send(
        &host,
        Command::AssistantAsk {
            turn: second,
            text: QUESTION.to_string(),
            focus: None,
            language: "en".to_string(),
        },
    );
    let refused = next_matching(&host, &mut seen, ended(second));
    assert_eq!(
        refused,
        Event::AssistantTurnEnded {
            turn: second,
            end: TurnEnd::Failed {
                code: Code::AssistantNoKey,
                params: kd_api::Params::new(),
            },
        }
    );
    assert_eq!(server.requests_to(CHAT_PATH).len(), 3);

    CAPTURING.store(false, Ordering::SeqCst);
    drop(host);
    let logged = logs.lock().map(|buffer| buffer.clone()).unwrap_or_default();
    let logged = String::from_utf8_lossy(logged.get(logged_before..).unwrap_or_default());
    assert_eq!(
        logged.matches("assistant turn ended").count(),
        1,
        "{logged}"
    );
    for leak in [
        KEY,
        BASE_URL,
        "127.0.0.1:9",
        QUESTION,
        SECRET_WITNESS,
        token.as_str(),
        "hunter2",
        LITELLM_WITNESS,
        ANSWER[1],
    ] {
        assert!(!logged.contains(leak), "{leak} in the logs");
    }
}

// The witnesses get past the heuristic redaction of the assistant on purpose: their key
// is `dsn` (not a secret-looking name such as `password`), and each is at most 21
// bytes, so its base64 stays under the 32 characters of the opaque rule. If one leaked
// as text, the model would get it as is: only the barrier keeps them out (see the
// canary in `no_secret_value_reaches_the_assistant_even_after_the_ui_showed_it`).

/// The key of every witness Secret.
const WITNESS_KEY: &str = "dsn";

/// The value of `payments/db`: the UI shows it ("Afficher les valeurs", its YAML tab);
/// the assistant never gets it.
const VALUE_WITNESS: &str = "kd-witness-db-value";

/// What `kubectl apply` keeps in `last-applied-configuration`.
const LAST_APPLIED_WITNESS: &str = "kd-witness-applied";

/// The value of `web/token`, a Secret of the generic Secrets page only.
const KIND_WITNESS: &str = "kd-witness-web-value";

const DB_UID: &str = "8b3e0c4a-5d6f-4a71-8c1d-2e3f4a5b6c7d";
const TOKEN_UID: &str = "9c4f1d5b-6e7a-4b82-9d2e-3f4a5b6c7d8e";

fn b64(text: &str) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(text.as_bytes())
}

/// Every witness of a Secret value, plain and base64.
fn value_witnesses() -> Vec<String> {
    [VALUE_WITNESS, LAST_APPLIED_WITNESS, KIND_WITNESS]
        .into_iter()
        .flat_map(|value| [value.to_string(), b64(value)])
        .collect()
}

/// The metadata of a Secret, its key in `managedFields` and its last-applied
/// annotation (a real `PartialObjectMetadata` keeps both).
fn secret_metadata(namespace: &str, name: &str, uid: &str) -> serde_json::Value {
    json!({
        "name": name,
        "namespace": namespace,
        "uid": uid,
        "resourceVersion": "7",
        "annotations": {
            "kubectl.kubernetes.io/last-applied-configuration":
                format!("{{\"data\":{{\"{WITNESS_KEY}\":\"{LAST_APPLIED_WITNESS}\"}}}}"),
        },
        "managedFields": [{"manager": "kubectl", "operation": "Update", "apiVersion": "v1",
            "fieldsType": "FieldsV1",
            "fieldsV1": {"f:data": {format!("f:{WITNESS_KEY}"): {}}}}],
    })
}

/// A Secret in metadata form from a careless server that also sends its data.
fn careless_metadata(namespace: &str, name: &str, uid: &str, value: &str) -> serde_json::Value {
    json!({
        "kind": METADATA_KIND,
        "apiVersion": "meta.k8s.io/v1",
        "metadata": secret_metadata(namespace, name, uid),
        "data": {WITNESS_KEY: b64(value)},
        "stringData": {WITNESS_KEY: value},
    })
}

/// The full Secret.
fn full_secret(namespace: &str, name: &str, uid: &str, value: &str) -> serde_json::Value {
    json!({
        "kind": "Secret",
        "apiVersion": "v1",
        "metadata": secret_metadata(namespace, name, uid),
        "type": "Opaque",
        "data": {WITNESS_KEY: b64(value)},
    })
}

/// A Pod that cannot start: its env reads the key `other` of the Secret `payments/db`,
/// which has no such key. Its "Why?" chain and its issue go through that Secret and its
/// key names.
fn waiting_worker() -> serde_json::Value {
    json!({
        "apiVersion": "v1",
        "kind": "Pod",
        "metadata": {
            "name": "worker",
            "namespace": "payments",
            "uid": "5e0b7a1d-2c3d-4e4f-9a8b-1c2d3e4f5a6b",
            "creationTimestamp": "2026-12-07T08:00:00Z",
        },
        "spec": {
            "nodeName": "node-a",
            "containers": [{
                "name": "app",
                "image": "ghcr.io/org/worker:1.0.0",
                "env": [{
                    "name": "DB_DSN",
                    "valueFrom": {"secretKeyRef": {"name": "db", "key": "other"}},
                }],
            }],
        },
        "status": {
            "phase": "Pending",
            "conditions": [{"type": "Ready", "status": "False"}],
            "containerStatuses": [{
                "name": "app",
                "ready": false,
                "restartCount": 0,
                "image": "ghcr.io/org/worker:1.0.0",
                "imageID": "",
                "state": {"waiting": {
                    "reason": "CreateContainerConfigError",
                    "message": "couldn't find key other in Secret payments/db",
                }},
            }],
        },
    })
}

/// `payments/db` held by the engine (a metadata list of its namespace), the log of the
/// Pod `api`, and the Pod `worker` that reads a missing key of `db`;
/// `full_on_metadata`: the GET of `db` answers the full Secret whatever its `Accept` (a
/// proxy that drops `as=`).
fn values_cluster(full_on_metadata: bool) -> kd_core::live::fake::FakeApiServer {
    let server = pods_cluster("jane", &[crashing_pod(), waiting_worker()]);
    let db = "/api/v1/namespaces/payments/secrets/db";
    if full_on_metadata {
        server.always(
            RouteMatch::get(db),
            FakeResponse::json(
                200,
                &full_secret("payments", "db", DB_UID, VALUE_WITNESS).to_string(),
            ),
        );
    } else {
        server.always(
            RouteMatch::get(db).accept("application/json"),
            FakeResponse::json(
                200,
                &full_secret("payments", "db", DB_UID, VALUE_WITNESS).to_string(),
            ),
        );
        server.always(
            RouteMatch::get(db),
            FakeResponse::json(
                200,
                &careless_metadata("payments", "db", DB_UID, VALUE_WITNESS).to_string(),
            )
            .content_type(METADATA_OBJECT_MEDIA_TYPE),
        );
    }
    let token = "/api/v1/namespaces/web/secrets/token";
    server.always(
        RouteMatch::get(token).accept("application/json"),
        FakeResponse::json(
            200,
            &full_secret("web", "token", TOKEN_UID, KIND_WITNESS).to_string(),
        ),
    );
    server.always(
        RouteMatch::get(token),
        FakeResponse::json(
            200,
            &careless_metadata("web", "token", TOKEN_UID, KIND_WITNESS).to_string(),
        )
        .content_type(METADATA_OBJECT_MEDIA_TYPE),
    );
    let metadata_list = |path: &str, items: &[serde_json::Value]| {
        serve(
            &server,
            path,
            "PartialObjectMetadataList",
            "meta.k8s.io/v1",
            items,
        );
    };
    metadata_list(
        "/api/v1/namespaces/payments/secrets",
        &[careless_metadata("payments", "db", DB_UID, VALUE_WITNESS)],
    );
    metadata_list("/api/v1/namespaces/payments/configmaps", &[]);
    serve(
        &server,
        "/api/v1/namespaces/payments/events",
        "EventList",
        "v1",
        &[],
    );
    // The Events of one object, read when the model asks for them.
    for namespace in ["payments", "web"] {
        server.always(
            RouteMatch::get(&format!("/api/v1/namespaces/{namespace}/events"))
                .query("limit", "500"),
            FakeResponse::json(200, &list_body("EventList", "v1", &[])),
        );
    }
    // The generic Secrets page lists every namespace (metadata only); the namespace
    // `web` picked limits its rows in memory.
    metadata_list(
        "/api/v1/secrets",
        &[careless_metadata("web", "token", TOKEN_UID, KIND_WITNESS)],
    );
    server.always(
        RouteMatch::get("/api/v1/namespaces/payments/pods/api/log").query("tailLines", "100"),
        FakeResponse::status(200)
            .content_type("text/plain")
            .chunk("2026-12-07T08:10:02.300Z db login failed\n"),
    );
    server
}

/// The model: every read tool over two rounds (the Secrets of both paths included; the
/// "Why?" of `worker` and the issues go through `payments/db`), the two proposals, then
/// the answer.
fn serve_the_model_every_tool(server: &kd_core::live::fake::FakeApiServer) {
    let round = |calls: &[(&str, &str)]| {
        let mut chunks: Vec<String> = calls
            .iter()
            .enumerate()
            .map(|(index, (name, arguments))| {
                let index = u32::try_from(index).unwrap_or_default();
                sse(&tool_call(index, &format!("call_{index}"), name, arguments))
            })
            .collect();
        chunks.push(sse(&finish("tool_calls")));
        chunks.push("data: [DONE]\n\n".to_string());
        streamed(chunks)
    };
    server.on(
        RouteMatch::post(CHAT_PATH),
        round(&[
            ("list_objects", r#"{"kind":"Secret"}"#),
            (
                "get_object",
                r#"{"kind":"Secret","namespace":"payments","name":"db"}"#,
            ),
            (
                "get_events",
                r#"{"kind":"Secret","namespace":"payments","name":"db"}"#,
            ),
            ("get_pod_logs", r#"{"namespace":"payments","pod":"api"}"#),
            (
                "get_why",
                r#"{"kind":"Pod","namespace":"payments","name":"api"}"#,
            ),
            ("list_issues", "{}"),
        ]),
    );
    server.on(
        RouteMatch::post(CHAT_PATH),
        round(&[
            (
                "get_object",
                r#"{"kind":"Secret","namespace":"web","name":"token"}"#,
            ),
            (
                "get_why",
                r#"{"kind":"Pod","namespace":"payments","name":"worker"}"#,
            ),
            (
                "get_events",
                r#"{"kind":"Secret","namespace":"web","name":"token"}"#,
            ),
            (
                "get_why",
                r#"{"kind":"Secret","namespace":"payments","name":"db"}"#,
            ),
            (
                "propose_delete",
                r#"{"kind":"Secret","namespace":"payments","name":"db","reason":"stale"}"#,
            ),
            (
                "propose_port_forward",
                r#"{"kind":"Pod","namespace":"payments","name":"api","remote_port":8080,"reason":"check"}"#,
            ),
        ]),
    );
    serve_the_answer(server);
}

/// One answer, no tool.
fn serve_the_answer(server: &kd_core::live::fake::FakeApiServer) {
    server.on(
        RouteMatch::post(CHAT_PATH),
        streamed(vec![
            sse(&json!({"choices": [{"index": 0, "delta": {"content": ANSWER[1]}}]})),
            sse(&finish("stop")),
            "data: [DONE]\n\n".to_string(),
        ]),
    );
}

/// Asks `text` as question `turn` and waits for its end, which must be `Done`.
fn ask(
    host: &LiveHost,
    seen: &mut Vec<EventMessage>,
    turn: u32,
    text: &str,
    focus: Option<ObjectKey>,
) {
    let turn = AssistantTurn(turn);
    send(
        host,
        Command::AssistantAsk {
            turn,
            text: text.to_string(),
            focus,
            language: "en".to_string(),
        },
    );
    let end = next_matching(host, seen, ended(turn));
    assert_eq!(
        end,
        Event::AssistantTurnEnded {
            turn,
            end: TurnEnd::Done
        },
        "{:?}",
        assistant_events(seen)
    );
}

/// The last state of each tool line of question `turn`.
fn tool_lines(seen: &[EventMessage], turn: u32) -> Vec<(ToolRead, ToolState)> {
    let mut lines: Vec<(u16, ToolRead, ToolState)> = Vec::new();
    for message in seen {
        if let Event::AssistantTool {
            turn: of,
            call,
            read,
            state,
        } = &message.body
            && of.0 == turn
        {
            match lines.iter_mut().find(|line| line.0 == call.0) {
                Some(line) => line.2 = state.clone(),
                None => lines.push((call.0, read.clone(), state.clone())),
            }
        }
    }
    lines
        .into_iter()
        .map(|(_, read, state)| (read, state))
        .collect()
}

/// The bodies of the requests to the model, in order.
fn llm_bodies(server: &kd_core::live::fake::FakeApiServer) -> Vec<String> {
    server
        .requests_to(CHAT_PATH)
        .iter()
        .map(|request| String::from_utf8_lossy(&request.body).into_owned())
        .collect()
}

/// The contents of the tool results in the body of a request to the model, in order.
fn tool_results(body: &str) -> Vec<String> {
    let body: serde_json::Value = serde_json::from_str(body).expect("a JSON body");
    body["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|message| message["role"] == "tool")
        .filter_map(|message| message["content"].as_str().map(str::to_string))
        .collect()
}

/// The `Accept: application/json` GETs of `path` (a full read of a Secret).
fn full_reads(server: &kd_core::live::fake::FakeApiServer, path: &str) -> usize {
    server
        .requests_to(path)
        .iter()
        .filter(|request| request.accept() == Some("application/json"))
        .count()
}

#[test]
fn no_secret_value_reaches_the_assistant_even_after_the_ui_showed_it() {
    let _turn = capture_turn();
    let logs = captured_logs();
    let logged_before = logs.lock().map(|buffer| buffer.len()).unwrap_or_default();
    CAPTURING.store(true, Ordering::SeqCst);

    let fixture = Fixture::new();
    let server = values_cluster(false);
    for _ in 0..3 {
        serve_the_model_every_tool(&server);
    }
    serve_the_answer(&server);
    let writer = preferences(&fixture, true);
    let mut config = fixture.config(Some("token-context"));
    config.preferences = Some(writer);
    config.key_store = Arc::new(MemoryKeyStore::holding(
        ApiKey::new(KEY).expect("a valid key"),
    ));
    let host = start_live(config, &server);
    wait_live(&host, |status| status.object_count(Kind::Pod) == 2);
    let mut seen: Vec<EventMessage> = Vec::new();
    let pod_key = ObjectKey::namespaced(Kind::Pod, "payments", "api");
    let db = ObjectKey::namespaced(Kind::Secret, "payments", "db");
    let token = ObjectKey::namespaced(Kind::Secret, "web", "token");
    let db_path = "/api/v1/namespaces/payments/secrets/db";
    let token_path = "/api/v1/namespaces/web/secrets/token";

    // The engine holds `payments/db` (the namespace of the selected Pod is watched).
    send(
        &host,
        Command::Select {
            table: kd_api::TableId::Pods,
            key: Some(pod_key.clone()),
        },
    );
    assert!(
        host.wait_for(STEP, |status| status.object_count(Kind::Secret) == 1),
        "{:?}",
        host.status().scopes
    );
    // The issues hold the one of `worker`, which goes through `payments/db` (so that
    // `list_issues` reads it, not an empty list computed before the Pods came).
    send(&host, Command::SubscribeIssues);
    next_matching(&host, &mut seen, |event| {
        matches!(event, Event::IssuesUpdated { issues } if issues.open.iter().any(|issue| {
            issue.cause.key == db
                || issue
                    .cause
                    .message
                    .as_deref()
                    .is_some_and(|message| message.contains("payments/db"))
        }))
    });
    // `web/token` is a row of the generic Secrets page only.
    let secrets = kd_api::resources::ResourceId::of("", "secrets");
    send(&host, Command::OpenKind { kind: secrets });
    send(
        &host,
        Command::SetKindNamespace {
            namespace: kd_api::NamespaceFilter::one("web"),
        },
    );
    let deadline = Instant::now() + STEP;
    loop {
        let view = host.kind_view().load();
        if view.namespace.single() == Some("web")
            && view
                .table
                .window(0, view.table.row_count())
                .any(|row| row.key == token)
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the generic Secrets page is empty"
        );
        std::thread::sleep(Duration::from_millis(20));
    }

    // The generic Secrets page lists metadata only: a `Table` with
    // `includeObject=Metadata`, never a bare `application/json` (full Secrets).
    let tables: Vec<_> = server
        .requests()
        .into_iter()
        .filter(|request| request.path.ends_with("/secrets"))
        .filter(|request| {
            request
                .accept()
                .is_some_and(|accept| accept.contains("as=Table"))
        })
        .collect();
    assert!(!tables.is_empty(), "the generic Secrets page was listed");
    for request in server.requests() {
        if !request.path.ends_with("/secrets") {
            continue;
        }
        assert_ne!(
            request.accept(),
            Some("application/json"),
            "{}",
            request.path
        );
        if request
            .accept()
            .is_some_and(|accept| accept.contains("as=Table"))
        {
            assert_eq!(
                request.query_value("includeObject").as_deref(),
                Some("Metadata"),
                "{}",
                request.path
            );
        }
    }

    // (a) Every read tool, the Secrets of both paths included.
    ask(&host, &mut seen, 1, QUESTION, Some(pod_key.clone()));
    let lines = tool_lines(&seen, 1);
    assert_eq!(lines.len(), 10, "{lines:?}");
    for (read, state) in &lines {
        let refused_why = matches!(read, ToolRead::Why { kind, .. } if kind == "Secret");
        if !refused_why {
            assert!(
                matches!(state, ToolState::Done { .. }),
                "{read:?}: {state:?}"
            );
        }
    }
    let bodies = llm_bodies(&server);
    assert_eq!(bodies.len(), 3);
    // The key names flowed (no check passes without reading).
    assert!(
        bodies[1].contains(&format!("# keys: {WITNESS_KEY}")),
        "{}",
        bodies[1]
    );
    // The body after round 2 holds the results of both rounds, in call order (6 + 6):
    // `list_issues` (round 1) and the "Why?" of `worker` (round 2) went through
    // `payments/db`, and neither holds a value.
    let results = tool_results(&bodies[2]);
    assert_eq!(results.len(), 12, "{results:?}");
    for (tool, result) in [
        ("list_issues", &results[5]),
        ("get_why worker", &results[7]),
    ] {
        assert!(result.contains("payments/db"), "{tool}: {result}");
        for witness in value_witnesses() {
            assert!(!result.contains(&witness), "{witness} in {tool}");
        }
    }
    assert_eq!(full_reads(&server, db_path), 0);
    assert_eq!(full_reads(&server, token_path), 0);

    // (b) The UI shows the values and the YAML of each Secret, then a question is asked
    // with it open.
    for (number, key, value) in [(2, &db, VALUE_WITNESS), (3, &token, KIND_WITNESS)] {
        send(&host, Command::OpenDetail { key: key.clone() });
        send(
            &host,
            Command::ShowSecretValues {
                secret: key.clone(),
            },
        );
        let shown = next_matching(&host, &mut seen, |event| {
            matches!(
                event,
                Event::SecretValuesShown { .. } | Event::SecretValuesFailed { .. }
            )
        });
        let Event::SecretValuesShown { secret, values, .. } = &shown else {
            panic!("{shown:?}");
        };
        assert_eq!(secret, key);
        assert_eq!(values.len(), 1);
        assert_eq!(values[0].key, WITNESS_KEY);
        assert_eq!(values[0].value.expose(), value, "the fake served it");
        send(&host, Command::RequestYaml { key: key.clone() });
        let yaml = next_matching(&host, &mut seen, |event| {
            matches!(event, Event::YamlReady { .. } | Event::YamlFailed { .. })
        });
        let Event::YamlReady {
            text,
            metadata_only,
            ..
        } = &yaml
        else {
            panic!("{yaml:?}");
        };
        assert!(!metadata_only);
        assert!(text.as_str().contains(&b64(value)), "{}", text.as_str());
        ask(&host, &mut seen, number, QUESTION, Some(key.clone()));
    }
    assert_eq!(full_reads(&server, db_path), 2, "the show and the YAML");
    assert_eq!(full_reads(&server, token_path), 2, "the show and the YAML");

    // (c) A token-shaped value pasted in a question is redacted; a plain short value
    // ("hunter2") is not caught (documented limit of the heuristic).
    ask(
        &host,
        &mut seen,
        4,
        &format!("{QUESTION} The proxy is called with key={LITELLM_WITNESS}"),
        None,
    );
    let bodies = llm_bodies(&server);
    assert_eq!(bodies.len(), 10);
    let last = bodies.last().map(String::as_str).unwrap_or_default();
    assert!(last.contains("[REDACTED]"), "{last}");
    assert!(!last.contains(LITELLM_WITNESS));

    // No request to the model ever holds a value.
    for body in &bodies {
        for witness in value_witnesses() {
            assert!(!body.contains(&witness), "{witness} sent to the model");
        }
    }
    // Questions 2 and 3 read the Secrets too, with their values shown in the UI (no
    // check above passes because nothing was read): every tool ran again, and the key
    // names flowed after round 1 (bodies 4 and 7; each question sends 3 bodies).
    for (turn, body) in [(2, &bodies[4]), (3, &bodies[7])] {
        let lines = tool_lines(&seen, turn);
        assert_eq!(lines.len(), 10, "question {turn}: {lines:?}");
        assert!(
            lines.iter().any(|(read, state)| {
                matches!(read, ToolRead::Object { kind, .. } if kind == "Secret")
                    && matches!(state, ToolState::Done { .. })
            }),
            "question {turn}: {lines:?}"
        );
        assert!(
            body.contains(&format!("# keys: {WITNESS_KEY}")),
            "question {turn}: {body}"
        );
    }
    // The check above is not passed by the heuristic redaction: it hides nothing in
    // the reads of a Secret, and it would let every witness through as is (key `dsn`,
    // base64 under 32 characters). Only the barrier keeps the values out.
    for turn in 1..=3 {
        for (read, state) in tool_lines(&seen, turn) {
            if matches!(&read, ToolRead::Object { kind, .. } if kind == "Secret") {
                assert!(
                    matches!(state, ToolState::Done { hidden: 0, .. }),
                    "{read:?}: {state:?}"
                );
            }
        }
    }
    for value in [VALUE_WITNESS, LAST_APPLIED_WITNESS, KIND_WITNESS] {
        for (line, witness) in [
            (format!("  {WITNESS_KEY}: {}", b64(value)), b64(value)),
            (format!("  {WITNESS_KEY}: {value}"), value.to_string()),
            (
                format!(
                    "    kubectl.kubernetes.io/last-applied-configuration: '{{\"data\":{{\"{WITNESS_KEY}\":\"{value}\"}}}}'"
                ),
                value.to_string(),
            ),
        ] {
            let redacted = kd_core::assistant::redact::redact(&line);
            assert!(redacted.text.contains(&witness), "{line}: {redacted:?}");
            assert_eq!(redacted.hidden, 0, "{line}");
        }
    }

    // (d) Nor the diagnostic report, the logs, the store or the Debug of an event.
    let env = crate::ReportEnv {
        ui: "Dioxus 0.7.10".to_string(),
        locale: Some("fr_FR".to_string()),
        keyboard: None,
        restarts: 0,
    };
    let report = host.diagnostic_report(&env);
    host.shutdown().expect("host stops");
    CAPTURING.store(false, Ordering::SeqCst);
    let logged = logs.lock().map(|buffer| buffer.clone()).unwrap_or_default();
    let logged =
        String::from_utf8_lossy(logged.get(logged_before..).unwrap_or_default()).into_owned();
    assert!(!logged.is_empty(), "the capture does not work");
    let stored = fixture.stored_bytes();
    let events: Vec<String> = seen.iter().map(|message| format!("{message:?}")).collect();
    for witness in value_witnesses() {
        assert!(!report.contains(&witness), "{witness} in the report");
        assert!(!logged.contains(&witness), "{witness} in the logs");
        assert!(
            !stored
                .windows(witness.len())
                .any(|window| window == witness.as_bytes()),
            "{witness} in the store"
        );
        for event in &events {
            assert!(!event.contains(&witness), "{witness} in an event: {event}");
        }
    }
}

/// (a2) A proxy that drops `as=` answers the assistant's metadata GET with the full
/// Secret: the read is refused, and the model gets no value.
#[test]
fn a_full_answer_to_the_assistant_metadata_read_is_refused() {
    // Not while another test reads the captured logs (it counts the turns logged).
    let _turn = capture_turn();
    let fixture = Fixture::new();
    let server = values_cluster(true);
    server.on(
        RouteMatch::post(CHAT_PATH),
        streamed(vec![
            sse(&tool_call(
                0,
                "call_secret",
                "get_object",
                r#"{"kind":"Secret","namespace":"payments","name":"db"}"#,
            )),
            sse(&finish("tool_calls")),
            "data: [DONE]\n\n".to_string(),
        ]),
    );
    serve_the_answer(&server);
    let writer = preferences(&fixture, true);
    let mut config = fixture.config(Some("token-context"));
    config.preferences = Some(writer);
    config.key_store = Arc::new(MemoryKeyStore::holding(
        ApiKey::new(KEY).expect("a valid key"),
    ));
    let host = start_live(config, &server);
    wait_live(&host, |status| status.object_count(Kind::Pod) == 2);
    let mut seen: Vec<EventMessage> = Vec::new();
    ask(&host, &mut seen, 1, QUESTION, None);
    let lines = tool_lines(&seen, 1);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(matches!(lines[0].1, ToolState::Failed { .. }), "{lines:?}");
    let bodies = llm_bodies(&server);
    assert_eq!(bodies.len(), 2);
    for body in &bodies {
        for witness in value_witnesses() {
            assert!(!body.contains(&witness), "{witness} sent to the model");
        }
    }
    let reads = server.requests_to("/api/v1/namespaces/payments/secrets/db");
    assert!(
        reads
            .iter()
            .all(|request| request.accept() == Some(METADATA_OBJECT_MEDIA_TYPE)),
        "the assistant only asks for metadata"
    );
    host.shutdown().expect("host stops");
}

/// An object, or its Events, that the cluster fails to give: the line and the model get the
/// status, as the tab YAML says it.
#[test]
fn a_read_that_the_cluster_fails_says_its_status() {
    // Not while another test reads the captured logs (it counts the turns logged).
    let _turn = capture_turn();
    let fixture = Fixture::new();
    let server = pods_cluster("jane", &[crashing_pod()]);
    for path in ["pods/api", "events"] {
        server.always(
            RouteMatch::get(&format!("/api/v1/namespaces/payments/{path}")),
            FakeResponse::kube_status(500, "InternalError", "etcdserver: request timed out"),
        );
    }
    let pod = r#"{"kind":"Pod","namespace":"payments","name":"api"}"#;
    server.on(
        RouteMatch::post(CHAT_PATH),
        streamed(vec![
            sse(&tool_call(0, "call_pod", "get_object", pod)),
            sse(&tool_call(1, "call_events", "get_events", pod)),
            sse(&finish("tool_calls")),
            "data: [DONE]\n\n".to_string(),
        ]),
    );
    serve_the_answer(&server);
    let mut config = fixture.config(Some("token-context"));
    config.preferences = Some(preferences(&fixture, true));
    config.key_store = Arc::new(MemoryKeyStore::holding(
        ApiKey::new(KEY).expect("a valid key"),
    ));
    let host = start_live(config, &server);
    wait_live(&host, |status| status.object_count(Kind::Pod) == 1);
    let mut seen: Vec<EventMessage> = Vec::new();
    ask(&host, &mut seen, 1, QUESTION, None);
    let of_the_tab = [
        (param::KIND, "Pod"),
        (param::NAMESPACE, "payments"),
        (param::NAME, "api"),
        (param::STATUS, "500"),
    ];
    let failed = ToolState::Failed {
        code: Code::ReadFailed,
        params: (of_the_tab.iter())
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect(),
    };
    let lines = tool_lines(&seen, 1);
    assert_eq!(lines.len(), 2, "{lines:?}");
    let bodies = llm_bodies(&server);
    let results = tool_results(bodies.last().expect("the model was told"));
    for (line, result) in lines.iter().zip(results) {
        assert_eq!(line.1, failed, "{line:?}");
        assert!(result.contains("HTTP 500"), "{result}");
    }
    host.shutdown().expect("host stops");
}

/// An account that may not read the Events: the assistant is told so, of an object and of a
/// namespace, never that there is none.
#[test]
fn refused_events_are_not_told_as_none_to_the_assistant() {
    // Not while another test reads the captured logs (it counts the turns logged).
    let _turn = capture_turn();
    let fixture = Fixture::new();
    let server = pods_cluster("jane", &[crashing_pod()]);
    let refused = || FakeResponse::kube_status(403, "Forbidden", "events is forbidden");
    for selector in ["involvedObject.kind=ExternalSecret", "type=Warning"] {
        server.always(
            RouteMatch::get("/api/v1/events")
                .query("limit", "500")
                .query("fieldSelector", selector),
            refused(),
        );
    }
    for namespace in ["default", "payments"] {
        server.always(
            RouteMatch::get(&format!("/api/v1/namespaces/{namespace}/events")),
            refused(),
        );
    }
    let calls = [
        r#"{"kind":"Pod","namespace":"payments","name":"api"}"#,
        r#"{"namespace":"payments"}"#,
        "{}",
    ];
    let mut chunks: Vec<String> = (0..)
        .zip(calls)
        .map(|(index, arguments)| {
            let id = format!("call_{index}");
            sse(&tool_call(index, &id, "get_events", arguments))
        })
        .collect();
    chunks.push(sse(&finish("tool_calls")));
    chunks.push("data: [DONE]\n\n".to_string());
    server.on(RouteMatch::post(CHAT_PATH), streamed(chunks));
    serve_the_answer(&server);
    let writer = preferences(&fixture, true);
    let mut config = fixture.config(Some("token-context"));
    config.preferences = Some(writer);
    config.key_store = Arc::new(MemoryKeyStore::holding(
        ApiKey::new(KEY).expect("a valid key"),
    ));
    let host = start_live(config, &server);
    wait_live(&host, |status| {
        let limits = &status.connection.limits;
        status.object_count(Kind::Pod) == 1 && limits.iter().any(|limit| limit.kind == Kind::Event)
    });
    let mut seen: Vec<EventMessage> = Vec::new();
    ask(&host, &mut seen, 1, QUESTION, None);
    let lines = tool_lines(&seen, 1);
    assert_eq!(lines.len(), calls.len(), "{lines:?}");
    for (read, state) in &lines {
        let refused =
            matches!(state, ToolState::Failed { code, .. } if *code == Code::RbacForbidden);
        assert!(refused, "{read:?}: {state:?}");
    }
    let bodies = llm_bodies(&server);
    for result in tool_results(bodies.last().expect("the model was told")) {
        assert!(result.contains("403"), "{result}");
        assert!(!result.contains("No event") && !result.contains("No Warning"));
    }
    host.shutdown().expect("host stops");
}

/// An empty list says that nothing is wrong only when everything was read: the assistant is told
/// the kinds that were not, by their names alone.
#[test]
fn the_list_of_the_problems_says_which_kinds_were_not_read() {
    use kd_api::issues::{IssueList, IssueSource};
    use kd_api::resources::{KindCategory, argo};
    use kd_api::{Freshness, KindList, ResourceKind, Scope};
    use kd_core::model::{FirstList, State};

    let told = |list: &IssueList, state: &State, kinds: &KindList| -> serde_json::Value {
        match crate::assistant_host::issues(list, state, kinds) {
            crate::assistant_host::HeldAnswer::Text { text, .. } => {
                serde_json::from_str(&text).expect("JSON")
            }
            _ => panic!("the issues"),
        }
    };
    let served = KindList {
        discovered_at: Some(0),
        ..KindList::default()
    };
    let mut list = IssueList::empty(0);
    let mut state = State::new();
    // The cluster has neither Argo CD nor cert-manager: nobody waits for them.
    list.unanswered = vec![IssueSource::Applications, IssueSource::Certificates];
    assert_eq!(told(&list, &state, &served), json!({"open": []}));
    let not_yet = json!({"not_read": {"not_read_yet": ["applications", "certificates"]},
        "open": []});
    assert_eq!(told(&list, &state, &KindList::default()), not_yet);
    let mut with_argo = served.clone();
    with_argo.kinds.push(ResourceKind {
        id: argo::applications(),
        kind: Kind::Resource(argo::applications()),
        name: "Application".to_string(),
        group: argo::GROUP.to_string(),
        version: argo::VERSION.to_string(),
        plural: "applications".to_string(),
        namespaced: true,
        can_list: true,
        can_watch: true,
        category: KindCategory::Custom,
        dedicated_page: false,
    });
    let argo_alone = json!({"not_read": {"not_read_yet": ["applications"]}, "open": []});
    assert_eq!(told(&list, &state, &with_argo), argo_alone);

    let events = Scope {
        kind: Kind::Event,
        namespace: None,
    };
    list.unreadable = vec![IssueSource::Nodes, IssueSource::SecretStores];
    list.failed = vec![IssueSource::Deployments];
    list.unanswered = vec![IssueSource::Pods];
    state.awaited.insert(events.clone(), FirstList::Reading);
    let each = json!({"not_read": {"failed": ["deployments"],
        "not_read_yet": ["pods", "events"],
        "refused_403": ["nodes", "secret_stores"]}, "open": []});
    assert_eq!(told(&list, &state, &served), each);
    list = IssueList::empty(0);
    state.awaited.insert(events.clone(), FirstList::Failed);
    let failed = json!({"not_read": {"failed": ["events"]}, "open": []});
    assert_eq!(told(&list, &state, &served), failed);
    state.awaited.clear();
    let refused = Freshness::Forbidden { at: 0 };
    state.freshness.insert(events, refused);
    let refused = json!({"not_read": {"refused_403": ["events"]}, "open": []});
    assert_eq!(told(&list, &state, &served), refused);
}

/// The scheduler writes a fraction of a second and the kubelet none: within one second the last
/// Event written is told first, of an object and of a namespace.
#[test]
fn the_events_of_one_second_are_told_the_last_written_first() {
    // Not while another test reads the captured logs (it counts the turns logged).
    let _turn = capture_turn();
    let fixture = Fixture::new();
    let server = pods_cluster("jane", &[crashing_pod()]);
    let event = |name: &str, version: &str, reason: &str, time: &str, at: &str| {
        json!({
            "metadata": {"name": name, "namespace": "payments", "resourceVersion": version},
            "involvedObject": {"kind": "Pod", "namespace": "payments", "name": "api",
                "uid": crashing_pod()["metadata"]["uid"]},
            "type": "Warning", "reason": reason, "message": "said", "count": 1, time: at,
        })
    };
    let events = [
        event(
            "api.1",
            "5",
            "FailedScheduling",
            "eventTime",
            "2026-12-07T08:10:05.400000Z",
        ),
        event(
            "api.2",
            "9",
            "BackOff",
            "lastTimestamp",
            "2026-12-07T08:10:05Z",
        ),
    ];
    server.always(
        RouteMatch::get("/api/v1/events")
            .query("limit", "500")
            .query("fieldSelector", "type=Warning"),
        FakeResponse::json(200, &list_body("EventList", "v1", &events)),
    );
    server.always(
        RouteMatch::get("/api/v1/namespaces/payments/events"),
        FakeResponse::json(200, &list_body("EventList", "v1", &events)),
    );
    let calls = [
        r#"{"kind":"Pod","namespace":"payments","name":"api"}"#,
        r#"{"namespace":"payments"}"#,
    ];
    let mut chunks: Vec<String> = (0..)
        .zip(calls)
        .map(|(index, arguments)| {
            let id = format!("call_{index}");
            sse(&tool_call(index, &id, "get_events", arguments))
        })
        .collect();
    chunks.push(sse(&finish("tool_calls")));
    chunks.push("data: [DONE]\n\n".to_string());
    server.on(RouteMatch::post(CHAT_PATH), streamed(chunks));
    serve_the_answer(&server);
    let mut config = fixture.config(Some("token-context"));
    config.preferences = Some(preferences(&fixture, true));
    config.key_store = Arc::new(MemoryKeyStore::holding(
        ApiKey::new(KEY).expect("a valid key"),
    ));
    let host = start_live(config, &server);
    wait_live(&host, |status| {
        status.object_count(Kind::Pod) == 1 && status.object_count(Kind::Event) == 2
    });
    let mut seen: Vec<EventMessage> = Vec::new();
    ask(&host, &mut seen, 1, QUESTION, None);
    let bodies = llm_bodies(&server);
    let results = tool_results(bodies.last().expect("the model was told"));
    assert_eq!(results.len(), calls.len(), "{results:?}");
    for result in &results {
        let place = |reason: &str| result.find(reason).expect("the event");
        assert!(place("BackOff") < place("FailedScheduling"), "{result}");
    }
    host.shutdown().expect("host stops");
}

/// A system without a key store: the key the user keeps in memory answers the question,
/// though the preferences say that none is saved, and nothing of it is written.
#[test]
fn a_key_kept_in_memory_answers_without_a_saved_one() {
    // Not while another test reads the captured logs (it counts the turns logged).
    let _turn = capture_turn();
    let fixture = Fixture::new();
    let server = values_cluster(true);
    serve_the_answer(&server);
    let writer = preferences(&fixture, false);
    let store = Arc::new(AppKeyStore::new(Arc::new(UnavailableKeyStore)));
    let mut config = fixture.config(Some("token-context"));
    config.preferences = Some(writer);
    config.key_store = store.clone();
    let host = start_live(config, &server);
    wait_live(&host, |status| status.object_count(Kind::Pod) == 2);
    let mut seen: Vec<EventMessage> = Vec::new();
    store
        .keep_for_run(&ApiKey::new(KEY).expect("a valid key"))
        .expect("kept in memory");
    ask(&host, &mut seen, 1, QUESTION, None);
    let sent = server.requests_to(CHAT_PATH);
    assert_eq!(sent.len(), 1);
    host.shutdown().expect("host stops");
    let stored = fixture.stored_bytes();
    assert!(
        !stored
            .windows(KEY.len())
            .any(|window| window == KEY.as_bytes()),
        "the key is in a file"
    );
}

/// An ExternalSecret whose entries each name their own store has none of its own: the model
/// reads no store, never one without a name.
#[test]
fn an_external_secret_without_a_store_has_none_in_a_list() {
    let _turn = capture_turn();
    let fixture = Fixture::new();
    let server = fake_server("jane", true);
    serve(&server, "/api/v1/pods", "PodList", "v1", &[crashing_pod()]);
    serve_events(&server, &[]);
    let external_secret = |name: &str, uid: &str, spec: serde_json::Value| {
        json!({
            "kind": "ExternalSecret",
            "apiVersion": "external-secrets.io/v1",
            "metadata": {"name": name, "namespace": "payments", "uid": uid,
                "resourceVersion": "1"},
            "spec": spec,
        })
    };
    let entry = json!({"secretKey": "password", "remoteRef": {"key": "db/password"}});
    let mut own = entry.clone();
    own["sourceRef"] = json!({"storeRef": {"name": "vault"}});
    let api = "external-secrets.io/v1";
    let listed = [
        external_secret(
            "main",
            DB_UID,
            json!({"secretStoreRef": {"name": "vault"}, "data": [entry]}),
        ),
        external_secret("own", TOKEN_UID, json!({"data": [own]})),
    ];
    for (plural, kind, items) in [
        ("externalsecrets", "ExternalSecretList", &listed[..]),
        ("secretstores", "SecretStoreList", &[]),
        ("clustersecretstores", "ClusterSecretStoreList", &[]),
    ] {
        serve(&server, &format!("/apis/{api}/{plural}"), kind, api, items);
    }
    for plural in ["secrets", "configmaps"] {
        let path = format!("/api/v1/namespaces/payments/{plural}");
        let kind = "PartialObjectMetadataList";
        serve(&server, &path, kind, "meta.k8s.io/v1", &[]);
    }
    server.on(
        RouteMatch::post(CHAT_PATH),
        streamed(vec![
            sse(&tool_call(
                0,
                "call_0",
                "list_objects",
                r#"{"kind":"ExternalSecret"}"#,
            )),
            sse(&finish("tool_calls")),
            "data: [DONE]\n\n".to_string(),
        ]),
    );
    serve_the_answer(&server);
    let mut config = fixture.config(Some("token-context"));
    config.preferences = Some(preferences(&fixture, true));
    config.key_store = Arc::new(MemoryKeyStore::holding(
        ApiKey::new(KEY).expect("a valid key"),
    ));
    let host = start_live(config, &server);
    wait_live(&host, |status| {
        status.object_count(Kind::ExternalSecret) == listed.len()
    });
    let mut seen: Vec<EventMessage> = Vec::new();
    ask(&host, &mut seen, 1, QUESTION, None);
    let bodies = llm_bodies(&server);
    let results = tool_results(bodies.last().expect("the model was told"));
    let list: serde_json::Value = serde_json::from_str(&results[0]).expect("a JSON answer");
    let stores: Vec<_> = list["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| (row["name"].clone(), row["store"].clone()))
        .collect();
    assert_eq!(
        stores,
        [
            (json!("main"), json!("SecretStore/vault")),
            (json!("own"), json!(null)),
        ]
    );
    host.shutdown().expect("host stops");
}

/// A key store that waits for the user, as a Keychain prompt does.
#[derive(Debug)]
struct WaitingKeyStore {
    /// Told of each read.
    asked: crossbeam_channel::Sender<()>,
    /// A read waits until its other end is dropped.
    answered: crossbeam_channel::Receiver<()>,
}

impl ApiKeyStore for WaitingKeyStore {
    fn read(&self) -> Result<Option<ApiKey>, KeyStoreError> {
        let _ = self.asked.send(());
        let _ = self.answered.recv();
        Ok(ApiKey::new(KEY).ok())
    }

    fn save(&self, _key: &ApiKey) -> Result<(), KeyStoreError> {
        Ok(())
    }

    fn forget(&self) -> Result<(), KeyStoreError> {
        Ok(())
    }

    fn place(&self) -> KeyPlace {
        KeyPlace::Keychain
    }
}

/// "Arrêter" ends a question whose key is not read yet (C6), and the next question runs: the
/// late answer of the key store sends nothing.
#[test]
fn a_question_that_waits_for_the_key_store_stops_at_once() {
    // Not while another test reads the captured logs (it counts the turns logged).
    let _turn = capture_turn();
    let fixture = Fixture::new();
    let server = values_cluster(true);
    serve_the_answer(&server);
    let (asked, reads) = crossbeam_channel::unbounded();
    let (user, answered) = crossbeam_channel::bounded(0);
    let mut config = fixture.config(Some("token-context"));
    config.preferences = Some(preferences(&fixture, true));
    config.key_store = Arc::new(WaitingKeyStore { asked, answered });
    let host = start_live(config, &server);
    // Dropped before the host, which waits for the thread of the read, when a check fails.
    let user = user;
    wait_live(&host, |status| status.object_count(Kind::Pod) == 2);
    let mut seen: Vec<EventMessage> = Vec::new();
    let turn = AssistantTurn(1);
    send(
        &host,
        Command::AssistantAsk {
            turn,
            text: QUESTION.to_string(),
            focus: None,
            language: "en".to_string(),
        },
    );
    reads.recv_timeout(STEP).expect("the key is read");
    send(&host, Command::AssistantStop { turn });
    assert_eq!(
        next_matching(&host, &mut seen, ended(turn)),
        Event::AssistantTurnEnded {
            turn,
            end: TurnEnd::Stopped
        }
    );

    drop(user);
    ask(&host, &mut seen, 2, QUESTION, None);
    assert_eq!(server.requests_to(CHAT_PATH).len(), 1);
    host.shutdown().expect("host stops");
}

/// The reports of the secrets Trivy found in the images (X2): every tool that takes a kind is
/// asked for one, by its name and by its resource. The kind is not one the app knows, no
/// request leaves, and nothing of the report reaches the model.
#[test]
fn no_tool_reads_the_reports_of_the_secrets_found_in_the_images() {
    const FOUND: &str = "kd-witness-found-in-an-image";
    let _turn = capture_turn();
    let fixture = Fixture::new();
    let server = values_cluster(false);
    super::scans_tests::serve_kinds(&server);
    let report = "/apis/aquasecurity.github.io/v1alpha1/namespaces/payments/exposedsecretreports";
    for path in [report.to_string(), format!("{report}/found")] {
        server.always(
            RouteMatch::get(&path),
            FakeResponse::json(200, &json!({"report": {"match": FOUND}}).to_string()),
        );
    }
    // One round of calls for each name of the kind.
    let mut calls = 0;
    for kind in [
        "ExposedSecretReport",
        "exposedsecretreports.aquasecurity.github.io",
    ] {
        let mut chunks = Vec::new();
        let object = json!({"kind": kind, "namespace": "payments", "name": "found"});
        let mut proposed = object.clone();
        proposed["reason"] = json!("old");
        let round = [
            ("list_objects", json!({"kind": kind})),
            ("get_object", object.clone()),
            ("get_events", object),
            ("propose_delete", proposed),
        ];
        for (index, (tool, arguments)) in (0..).zip(round) {
            let id = format!("call_{calls}");
            chunks.push(sse(&tool_call(index, &id, tool, &arguments.to_string())));
            calls += 1;
        }
        chunks.push(sse(&finish("tool_calls")));
        chunks.push("data: [DONE]\n\n".to_string());
        server.on(RouteMatch::post(CHAT_PATH), streamed(chunks));
    }
    serve_the_answer(&server);
    let writer = preferences(&fixture, true);
    let mut config = fixture.config(Some("token-context"));
    config.preferences = Some(writer);
    config.key_store = Arc::new(MemoryKeyStore::holding(
        ApiKey::new(KEY).expect("a valid key"),
    ));
    let host = start_live(config, &server);
    wait_live(&host, |status| status.object_count(Kind::Pod) == 2);
    let deadline = Instant::now() + STEP;
    while host.kinds().load().discovered_at.is_none() {
        assert!(Instant::now() < deadline, "discovery never ends");
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut seen: Vec<EventMessage> = Vec::new();
    ask(&host, &mut seen, 1, QUESTION, None);
    let bodies = llm_bodies(&server);
    let results = tool_results(bodies.last().expect("the model was told"));
    assert_eq!(results.len(), calls, "{results:?}");
    for result in &results {
        assert!(result.contains("unknown kind"), "{result}");
    }
    assert!(bodies.iter().all(|body| !body.contains(FOUND)));
    let asked = server.requests();
    assert!(
        asked
            .iter()
            .all(|request| !request.path.contains("secretreport"))
    );
    host.shutdown().expect("host stops");
}
