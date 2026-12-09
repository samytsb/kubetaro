//! The cluster assistant of the live host over an in-process fake cluster
//! (`FakeApiServer`, the real auth layer, the real I/O thread). The same fake serves the
//! cluster routes and a fake OpenAI-compatible server (`POST /v1/chat/completions`, three
//! streamed answers): no network, no real model, no Keychain (`MemoryKeyStore`).
//!
//! - A question reads a Secret (metadata only) and the logs of a crash-looping Pod,
//!   proposes a delete, then answers: the events come in order, every LLM request carries
//!   the key as its bearer and never a witness value, nothing but GETs reach the cluster,
//!   no protected action nor port-forward starts, one log line per question and none
//!   holds the key, the URL, the question or a witness.
//! - Without a saved key, a question ends at once with `assistant.no_key` and no request.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use http::Method;
use kd_api::assistant::{AssistantTurn, Proposal, ToolRead, ToolState, TurnEnd};
use kd_api::{Code, Command, Event, EventMessage, Generation, Kind, ObjectKey};
use kd_core::decode_meta::{METADATA_KIND, METADATA_OBJECT_MEDIA_TYPE};
use kd_core::live::fake::{FakeResponse, RouteMatch};
use serde_json::json;

use super::protected_tests::{CAPTURING, capture_turn, captured_logs};
use super::tests::{Fixture, STEP, pods_cluster, start_live, wait_live};
use crate::assistant::{ApiKey, AssistantPrefs, MemoryKeyStore};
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
    // Nothing protected starts.
    assert!(
        !seen.iter().any(|message| matches!(
            message.body,
            Event::ConfirmationRequired { .. }
                | Event::DeleteRequested { .. }
                | Event::KeyRevealed { .. }
                | Event::ExecLaunched { .. }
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
