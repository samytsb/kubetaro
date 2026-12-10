//! The protected actions of the live host over an in-process fake cluster
//! (`FakeApiServer`, the real auth layer, the real I/O thread), with a recording
//! terminal launcher: no window opens and no real kubectl runs; the port-forward test
//! runs a fake script.
//!
//! - "Révéler la clé X": the confirmation (short name of an EKS context), only key X
//!   decoded, witness values of the other keys and of `last-applied-configuration`
//!   never in an event (JSON or `Debug`), a log line or the store; a 403 with the
//!   `kubectl auth can-i get secrets` command; a key absent at read; a value that is
//!   not UTF-8 shown as labelled base64; masked on `HideRevealed`.
//! - Exec: the script written next to the test, `open -a Terminal` recorded.
//! - Delete: nothing reaches the cluster before the exact object name, then exactly
//!   one `DELETE` with the uid precondition; the body of its answer is never read.
//! - Port-forward: a request reads the object once and runs nothing; "Démarrer" runs
//!   the fake kubectl with the exact arguments and the resolved environment; its whole
//!   group dies with the host; one log line per start and stop.

use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use base64::Engine as _;
use http::Method;
use kd_api::codes::param;
use kd_api::protected::{
    ExecShellChoice, HideReason, ProtectedAction, REVEAL_LIFETIME_MS, RevealedEncoding,
};
use kd_api::{Code, Command, Event, EventMessage, Generation, Kind, ObjectKey};
use kd_core::live::fake::{FakeResponse, RouteMatch};
use serde_json::{Value, json};

use super::tests::{Fixture, STEP, dataset_pods, pods_cluster, start_live, wait_live};
use crate::generation_of;
use crate::live::LiveHost;
use crate::settings::Platform;
use crate::terminal::{ExecConfig, LaunchCommand, LaunchResult, LauncherHandle, TerminalLauncher};

/// The value of the key revealed.
const WANTED: &str = "kd-witness-revealed-password";

/// Values of the other keys and of the annotations: never decoded, never anywhere.
const OTHERS: [&str; 2] = ["kd-witness-other-key", "kd-witness-last-applied"];

/// The context of the test: an EKS ARN with a static token.
const CONTEXT: &str = "arn:aws:eks:eu-west-1:123456789012:cluster/payments";

/// Whether log lines are kept: only while a test that reads them runs (here and in
/// `assistant_tests`), so that the other tests of the process do not fill the buffer.
pub(super) static CAPTURING: AtomicBool = AtomicBool::new(false);

/// Held by each test that reads the captured logs: one at a time, so that none stops
/// the capture while another one still runs.
static CAPTURE_TURN: Mutex<()> = Mutex::new(());

/// The turn of a test that reads the captured logs.
pub(super) fn capture_turn() -> MutexGuard<'static, ()> {
    CAPTURE_TURN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The log lines of the process, at every level, kept while [`CAPTURING`] (the
/// subscriber is installed once; no other test of this binary installs one).
pub(super) fn captured_logs() -> Arc<Mutex<Vec<u8>>> {
    static LOGS: OnceLock<Arc<Mutex<Vec<u8>>>> = OnceLock::new();
    LOGS.get_or_init(|| {
        let buffer = Arc::new(Mutex::new(Vec::new()));
        let writer = Arc::clone(&buffer);
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_ansi(false)
            .with_writer(move || BufferWriter(Arc::clone(&writer)))
            .finish();
        let installed = tracing::subscriber::set_global_default(subscriber).is_ok();
        assert!(
            installed,
            "the log capture must be the only global subscriber"
        );
        buffer
    })
    .clone()
}

struct BufferWriter(Arc<Mutex<Vec<u8>>>);

impl Write for BufferWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if CAPTURING.load(Ordering::SeqCst)
            && let Ok(mut buffer) = self.0.lock()
        {
            buffer.extend_from_slice(bytes);
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A launcher that records and says every terminal opened.
#[derive(Default)]
struct Recorder {
    launched: Mutex<Vec<LaunchCommand>>,
}

impl TerminalLauncher for Recorder {
    fn launch(&self, command: &LaunchCommand) -> LaunchResult {
        if let Ok(mut list) = self.launched.lock() {
            list.push(command.clone());
        }
        LaunchResult::Started
    }

    fn copy_to_clipboard(&self, _text: &str) -> bool {
        true
    }
}

fn base64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn secret_body(namespace: &str, name: &str, data: Value) -> String {
    json!({
        "kind": "Secret",
        "apiVersion": "v1",
        "metadata": {
            "name": name,
            "namespace": namespace,
            "annotations": {
                "kubectl.kubernetes.io/last-applied-configuration": OTHERS[1],
            },
        },
        "type": "Opaque",
        "data": data,
    })
    .to_string()
}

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

fn is_protected_answer(event: &Event) -> bool {
    matches!(
        event,
        Event::ConfirmationRequired { .. }
            | Event::ConfirmationRejected { .. }
            | Event::ActionUnavailable { .. }
            | Event::KeyRevealed { .. }
            | Event::RevealFailed { .. }
            | Event::RevealHidden { .. }
            | Event::ExecLaunched { .. }
            | Event::ExecCopied { .. }
            | Event::ExecUnavailable { .. }
            | Event::ExecFailed { .. }
            | Event::DeleteRequested { .. }
            | Event::DeleteFailed { .. }
    )
}

/// Asks for `action`, checks the dialog, confirms with the expected name and returns
/// the answer.
fn confirm(host: &LiveHost, seen: &mut Vec<EventMessage>, action: ProtectedAction) -> Event {
    send(
        host,
        Command::RequestProtectedAction {
            action: action.clone(),
        },
    );
    let Event::ConfirmationRequired { request } = next_matching(host, seen, is_protected_answer)
    else {
        panic!("no confirmation: {:?}", seen.last());
    };
    assert_eq!(request.context, CONTEXT);
    assert_eq!(request.expected, "payments");
    assert!(!request.ambiguous);
    assert_eq!(request.identity, "jane");
    assert_eq!(request.action, action);
    send(
        host,
        Command::ConfirmProtectedAction {
            request: request.request,
            typed: "payments".to_string(),
        },
    );
    next_matching(host, seen, |event| {
        is_protected_answer(event) && !matches!(event, Event::ConfirmationRequired { .. })
    })
}

fn reveal(namespace: &str, name: &str, key: &str) -> ProtectedAction {
    ProtectedAction::RevealKey {
        secret: ObjectKey::namespaced(Kind::Secret, namespace, name),
        key: key.to_string(),
    }
}

#[test]
fn reveal_and_exec_of_the_live_host_follow_the_plan() {
    let _turn = capture_turn();
    let logs = captured_logs();
    CAPTURING.store(true, Ordering::SeqCst);
    let fixture = Fixture::new();
    let kubectl = fixture.bin_dir().join("kubectl");
    std::fs::write(&kubectl, "").expect("fake kubectl (never run)");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&kubectl, std::fs::Permissions::from_mode(0o700))
            .expect("kubectl mode");
    }
    let scripts = fixture.root().join("scripts");
    std::fs::create_dir_all(&scripts).expect("script folder");

    let pods = dataset_pods(1);
    let namespace = pods[0]["metadata"]["namespace"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let pod_name = pods[0]["metadata"]["name"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let server = pods_cluster("jane", &pods);
    let api = format!("/api/v1/namespaces/{namespace}/secrets");
    server.always(
        RouteMatch::get(&format!("{api}/db")),
        FakeResponse::json(
            200,
            &secret_body(
                &namespace,
                "db",
                json!({
                    "other": base64(OTHERS[0].as_bytes()),
                    "password": base64(WANTED.as_bytes()),
                }),
            ),
        ),
    );
    server.always(
        RouteMatch::get(&format!("{api}/locked")),
        FakeResponse::kube_status(403, "Forbidden", "secrets \"locked\" is forbidden"),
    );
    server.always(
        RouteMatch::get(&format!("{api}/binary")),
        FakeResponse::json(
            200,
            &secret_body(
                &namespace,
                "binary",
                json!({"cert": base64(&[0xde, 0xad, 0xbe, 0xef])}),
            ),
        ),
    );

    let recorder = Arc::new(Recorder::default());
    let mut config = fixture.config(Some(CONTEXT));
    config.exec = ExecConfig {
        launcher: LauncherHandle(Arc::clone(&recorder) as Arc<dyn TerminalLauncher>),
        script_dir: Some(scripts.clone()),
        platform: Platform::MacOs,
    };
    let host = start_live(config, &server);
    wait_live(&host, |status| {
        status.object_count(Kind::Pod) == pods.len() && status.connection.identity.is_confirmed()
    });
    let mut seen: Vec<EventMessage> = Vec::new();

    // A reveal outside the key list of the open Secret detail is refused.
    send(
        &host,
        Command::RequestProtectedAction {
            action: reveal(&namespace, "db", "password"),
        },
    );
    let refused = next_matching(&host, &mut seen, is_protected_answer);
    assert!(
        matches!(
            refused,
            Event::ActionUnavailable {
                code: Code::ProtectedInvalidTarget,
                ..
            }
        ),
        "{refused:?}"
    );

    // The dialog, a wrong name, then the right one.
    let db = ObjectKey::namespaced(Kind::Secret, &namespace, "db");
    send(&host, Command::OpenDetail { key: db.clone() });
    send(
        &host,
        Command::RequestProtectedAction {
            action: reveal(&namespace, "db", "password"),
        },
    );
    let Event::ConfirmationRequired { request } =
        next_matching(&host, &mut seen, is_protected_answer)
    else {
        panic!("{:?}", seen.last());
    };
    assert_eq!(request.namespace.as_deref(), Some(namespace.as_str()));
    assert_eq!(request.object, db);
    send(
        &host,
        Command::ConfirmProtectedAction {
            request: request.request,
            typed: "Payments".to_string(),
        },
    );
    let rejected = next_matching(&host, &mut seen, is_protected_answer);
    assert!(
        matches!(
            rejected,
            Event::ConfirmationRejected {
                code: Code::ProtectedNameMismatch,
                ..
            }
        ),
        "{rejected:?}"
    );
    let before = crate::clock::system_now();
    send(
        &host,
        Command::ConfirmProtectedAction {
            request: request.request,
            typed: "payments".to_string(),
        },
    );
    let revealed = next_matching(&host, &mut seen, |event| {
        is_protected_answer(event) && !matches!(event, Event::ConfirmationRejected { .. })
    });
    let Event::KeyRevealed {
        value, expires_at, ..
    } = &revealed
    else {
        panic!("{revealed:?}");
    };
    assert_eq!(value.expose(), WANTED);
    assert_eq!(value.encoding(), RevealedEncoding::Text);
    assert!(*expires_at >= before + REVEAL_LIFETIME_MS);
    assert!(*expires_at <= crate::clock::system_now() + REVEAL_LIFETIME_MS);
    let sent_request = server
        .requests_to(&format!("{api}/db"))
        .into_iter()
        .next()
        .expect("one GET of the Secret");
    assert_eq!(sent_request.accept(), Some("application/json"));
    // "Masquer".
    send(&host, Command::HideRevealed);
    let hidden = next_matching(&host, &mut seen, is_protected_answer);
    assert!(
        matches!(
            hidden,
            Event::RevealHidden {
                reason: HideReason::Asked,
                ..
            }
        ),
        "{hidden:?}"
    );

    // 403: the can-i command and the user.
    send(
        &host,
        Command::OpenDetail {
            key: ObjectKey::namespaced(Kind::Secret, &namespace, "locked"),
        },
    );
    let failed = confirm(&host, &mut seen, reveal(&namespace, "locked", "password"));
    let Event::RevealFailed { code, params, .. } = &failed else {
        panic!("{failed:?}");
    };
    assert_eq!(*code, Code::RevealForbidden);
    assert_eq!(
        params.get(param::COMMAND).map(String::as_str),
        Some(
            format!("kubectl auth can-i get secrets --namespace={namespace} --context={CONTEXT}")
                .as_str()
        )
    );
    assert_eq!(params.get(param::USER).map(String::as_str), Some("jane"));

    // A key absent at read, and a value that is not UTF-8.
    send(
        &host,
        Command::OpenDetail {
            key: ObjectKey::namespaced(Kind::Secret, &namespace, "db"),
        },
    );
    let absent = confirm(&host, &mut seen, reveal(&namespace, "db", "token"));
    assert!(
        matches!(
            absent,
            Event::RevealFailed {
                code: Code::RevealKeyAbsent,
                ..
            }
        ),
        "{absent:?}"
    );
    send(
        &host,
        Command::OpenDetail {
            key: ObjectKey::namespaced(Kind::Secret, &namespace, "binary"),
        },
    );
    let binary = confirm(&host, &mut seen, reveal(&namespace, "binary", "cert"));
    let Event::KeyRevealed { value, .. } = &binary else {
        panic!("{binary:?}");
    };
    assert_eq!(value.encoding(), RevealedEncoding::Base64);
    assert_eq!(value.expose(), base64(&[0xde, 0xad, 0xbe, 0xef]));
    // Another object opened: masked.
    send(&host, Command::CloseDetail);
    let navigated = next_matching(&host, &mut seen, is_protected_answer);
    assert!(
        matches!(
            navigated,
            Event::RevealHidden {
                reason: HideReason::Navigation,
                ..
            }
        ),
        "{navigated:?}"
    );

    // Exec: the script, then `open -a Terminal`.
    let pod = ObjectKey::namespaced(Kind::Pod, &namespace, &pod_name);
    let launched = confirm(
        &host,
        &mut seen,
        ProtectedAction::Exec {
            pod: pod.clone(),
            container: "app".to_string(),
            shell: ExecShellChoice::Settings,
            language: "en".to_string(),
        },
    );
    assert!(
        matches!(&launched, Event::ExecLaunched { terminal, .. } if terminal == "Terminal"),
        "{launched:?}"
    );
    let commands = recorder
        .launched
        .lock()
        .map(|list| list.clone())
        .unwrap_or_default();
    assert_eq!(commands.len(), 1);
    let script_path = std::path::PathBuf::from(&commands[0].args[2]);
    assert!(script_path.starts_with(&scripts));
    let script = std::fs::read_to_string(&script_path).expect("the script");
    assert!(script.contains(&format!(
        "'{}' '--context={CONTEXT}' '--namespace={namespace}' 'exec' '-it' '{pod_name}' '-c' 'app' '--' 'sh'",
        kubectl.display()
    )));
    assert!(script.contains("export KUBECONFIG='"), "{script}");
    assert!(
        script.contains("tests/fixtures/live/kubeconfig.yaml'"),
        "{script}"
    );
    // The prompt of the script is in the language of the request (English).
    let press_enter =
        kd_catalog::Catalog::english().text(kd_catalog::keys::EXEC_SCRIPT_PRESS_ENTER);
    let quoted = kd_core::exec_script::sh_quote_str(&press_enter).expect("quoted");
    assert!(script.contains(&quoted), "{script}");
    let _ = std::fs::remove_file(&script_path);

    host.shutdown().expect("host stops");
    CAPTURING.store(false, Ordering::SeqCst);

    // No witness anywhere: events (JSON and Debug), logs, store files.
    let mut texts = Vec::new();
    for message in &seen {
        texts.push(serde_json::to_string(message).unwrap_or_default());
        texts.push(format!("{message:?}"));
    }
    let logged = logs.lock().map(|buffer| buffer.clone()).unwrap_or_default();
    assert!(
        !logged.is_empty(),
        "the host logged nothing: the capture does not work"
    );
    let stored = fixture.stored_bytes();
    let mut witnesses: Vec<String> = OTHERS.iter().map(|value| value.to_string()).collect();
    witnesses.extend(OTHERS.iter().map(|value| base64(value.as_bytes())));
    witnesses.push(WANTED.to_string());
    witnesses.push(base64(WANTED.as_bytes()));
    for witness in &witnesses {
        for text in &texts {
            assert!(
                !text.contains(witness.as_str()),
                "{witness} in an event: {text}"
            );
        }
        let in_bytes = |bytes: &[u8]| {
            bytes
                .windows(witness.len())
                .any(|window| window == witness.as_bytes())
        };
        assert!(!in_bytes(&logged), "{witness} in the logs");
        assert!(!in_bytes(&stored), "{witness} in the store");
    }
}

/// A value in the answer to the delete: the body is dropped unread.
const DELETED_WITNESS: &str = "kd-witness-deleted-object-value";

#[test]
fn a_delete_reaches_the_cluster_only_after_the_typed_name() {
    let _turn = capture_turn();
    let logs = captured_logs();
    let logged_before = logs.lock().map(|buffer| buffer.len()).unwrap_or_default();
    CAPTURING.store(true, Ordering::SeqCst);
    let fixture = Fixture::new();
    // No Secret metadata is watched by this cluster: a Pod, whose 200 answer carries a
    // witness (the Secret case is `kd-core`'s `a_secret_delete_answer_is_never_read`).
    let pods = dataset_pods(1);
    let text = |path: &str| {
        pods[0]
            .pointer(path)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let namespace = text("/metadata/namespace");
    let pod_name = text("/metadata/name");
    let uid = text("/metadata/uid");
    assert!(!uid.is_empty(), "the dataset Pod has a uid");
    let server = pods_cluster("jane", &pods);
    let path = format!("/api/v1/namespaces/{namespace}/pods/{pod_name}");
    let answer = json!({
        "kind": "Pod",
        "apiVersion": "v1",
        "metadata": {"name": pod_name, "namespace": namespace, "uid": uid,
            "annotations": {"witness": DELETED_WITNESS}},
        "data": {"value": base64(DELETED_WITNESS.as_bytes())},
    });
    server.always(
        RouteMatch::new(Method::DELETE, &path),
        FakeResponse::json(200, &answer.to_string()),
    );
    let host = start_live(fixture.config(Some(CONTEXT)), &server);
    wait_live(&host, |status| {
        status.object_count(Kind::Pod) == pods.len() && status.connection.identity.is_confirmed()
    });
    let deletes = || {
        server
            .requests()
            .iter()
            .filter(|sent| sent.method == Method::DELETE)
            .count()
    };
    let pod = ObjectKey::namespaced(Kind::Pod, &namespace, &pod_name);
    let action = ProtectedAction::Delete {
        object: pod.clone(),
    };
    let mut seen: Vec<EventMessage> = Vec::new();

    // The request: the dialog names the object and its uid; nothing is sent.
    send(
        &host,
        Command::RequestProtectedAction {
            action: action.clone(),
        },
    );
    let Event::ConfirmationRequired { request } =
        next_matching(&host, &mut seen, is_protected_answer)
    else {
        panic!("{:?}", seen.last());
    };
    assert_eq!(request.expected, pod_name);
    assert_eq!(request.short_name, "payments");
    assert_eq!(request.identity, "jane");
    let facts = request.delete.as_ref().expect("the delete facts");
    assert_eq!(facts.kind_name, "Pod");
    assert_eq!(facts.uid, uid);
    assert_eq!(deletes(), 0);

    // The cluster short name is not the name to type.
    send(
        &host,
        Command::ConfirmProtectedAction {
            request: request.request,
            typed: "payments".to_string(),
        },
    );
    let rejected = next_matching(&host, &mut seen, is_protected_answer);
    assert!(
        matches!(
            rejected,
            Event::ConfirmationRejected {
                code: Code::ProtectedNameMismatch,
                ..
            }
        ),
        "{rejected:?}"
    );
    assert_eq!(deletes(), 0);

    // Cancelled, then the old request confirmed: stale.
    send(&host, Command::CancelProtectedAction);
    send(
        &host,
        Command::ConfirmProtectedAction {
            request: request.request,
            typed: pod_name.clone(),
        },
    );
    let stale = next_matching(&host, &mut seen, is_protected_answer);
    assert!(
        matches!(
            stale,
            Event::ConfirmationRejected {
                code: Code::ProtectedRequestStale,
                ..
            }
        ),
        "{stale:?}"
    );
    assert_eq!(deletes(), 0);

    // A new request and the exact name: one DELETE, then `DeleteRequested`.
    send(&host, Command::RequestProtectedAction { action });
    let Event::ConfirmationRequired { request } =
        next_matching(&host, &mut seen, is_protected_answer)
    else {
        panic!("{:?}", seen.last());
    };
    send(
        &host,
        Command::ConfirmProtectedAction {
            request: request.request,
            typed: pod_name.clone(),
        },
    );
    let requested = next_matching(&host, &mut seen, |event| {
        is_protected_answer(event) && !matches!(event, Event::ConfirmationRequired { .. })
    });
    assert_eq!(
        requested,
        Event::DeleteRequested {
            object: pod.clone(),
            kind_name: "Pod".to_string(),
        }
    );
    host.shutdown().expect("host stops");
    CAPTURING.store(false, Ordering::SeqCst);

    // Exactly one DELETE in the whole run, on that path, with the exact body; no PUT,
    // no PATCH.
    let sent = server.requests();
    let deleted: Vec<_> = sent
        .iter()
        .filter(|sent| sent.method == Method::DELETE)
        .collect();
    assert_eq!(deleted.len(), 1, "{deleted:?}");
    assert_eq!(deleted[0].path, path);
    assert!(deleted[0].query_pairs().is_empty());
    let body: Value = serde_json::from_slice(&deleted[0].body).unwrap_or(Value::Null);
    assert_eq!(
        body,
        json!({"propagationPolicy": "Background", "preconditions": {"uid": uid}})
    );
    assert!(
        sent.iter()
            .all(|sent| sent.method != Method::PUT && sent.method != Method::PATCH),
        "nothing else changes the cluster"
    );

    // The answer was never read: no witness in an event or a log line; one log line.
    let logged = logs.lock().map(|buffer| buffer.clone()).unwrap_or_default();
    let logged =
        String::from_utf8_lossy(logged.get(logged_before..).unwrap_or_default()).into_owned();
    assert_eq!(logged.matches("delete answered").count(), 1, "{logged}");
    let encoded = base64(DELETED_WITNESS.as_bytes());
    for message in &seen {
        for text in [
            serde_json::to_string(message).unwrap_or_default(),
            format!("{message:?}"),
        ] {
            assert!(
                !text.contains(DELETED_WITNESS) && !text.contains(&encoded),
                "{text}"
            );
        }
    }
    assert!(!logged.contains(DELETED_WITNESS) && !logged.contains(&encoded));
}

/// The value of a variable of the resolved environment: kubectl gets it, no log line
/// ever holds it.
const FORWARD_ENV_WITNESS: &str = "kd-witness-forward-env";

fn is_forward_answer(event: &Event) -> bool {
    matches!(
        event,
        Event::PortForwardConfirmation { .. }
            | Event::PortForwardRejected { .. }
            | Event::PortForwardUnavailable { .. }
            | Event::PortForwardStarted { .. }
    )
}

/// Whether the process `pid` still exists (a zombie counts as gone).
fn process_alive(pid: u32) -> bool {
    let output = std::process::Command::new("/bin/ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .expect("ps");
    let stat = String::from_utf8_lossy(&output.stdout);
    let stat = stat.trim();
    !stat.is_empty() && !stat.starts_with('Z')
}

/// Waits (real time) until `condition` holds, up to `limit`.
fn wait_until(limit: Duration, mut condition: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < limit {
        if condition() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    condition()
}

#[test]
fn a_forward_starts_only_after_start_and_dies_with_the_host() {
    let _turn = capture_turn();
    let logs = captured_logs();
    CAPTURING.store(true, Ordering::SeqCst);
    let logged_before = logs.lock().map(|buffer| buffer.len()).unwrap_or_default();

    // The fake kubectl: its arguments, whether the witness variable came, its pid and
    // the pid of a grandchild, then the Forwarding line, then it sleeps. PATH is the
    // folder of the fakes only: every other program goes by its absolute path.
    let fixture = Fixture::new();
    let root = fixture.root().to_path_buf();
    let argv = root.join("argv");
    let env_file = root.join("env");
    let pids = root.join("pids");
    let runs = root.join("runs");
    let kubectl = fixture.bin_dir().join("kubectl");
    std::fs::write(
        &kubectl,
        format!(
            "#!/bin/sh\n\
             printf 'run\\n' >> '{runs}'\n\
             for arg in \"$@\"; do printf '%s\\n' \"$arg\"; done > '{argv}'\n\
             printf '%s\\n' \"${{KD_WITNESS_ENV:+set}}\" > '{env}'\n\
             /bin/sleep 300 &\n\
             printf '%s\\n%s\\n' \"$$\" \"$!\" > '{pids}'\n\
             for last; do :; done\n\
             printf 'Forwarding from 127.0.0.1:%s -> 80\\n' \"${{last%%:*}}\"\n\
             exec /bin/sleep 300\n",
            runs = runs.display(),
            argv = argv.display(),
            env = env_file.display(),
            pids = pids.display(),
        ),
    )
    .expect("fake kubectl");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&kubectl, std::fs::Permissions::from_mode(0o700))
            .expect("kubectl mode");
    }

    // A cluster that serves Services, and one Service with a TCP and a UDP port.
    let pods = dataset_pods(1);
    let server = pods_cluster("jane", &pods);
    let resource = |plural: &str, kind: &str, scope: &str| {
        json!({"resource": plural, "responseKind": {"kind": kind},
            "scope": scope, "verbs": ["get", "list", "watch"]})
    };
    let core = json!({"kind": "APIGroupDiscoveryList", "items": [
        {"metadata": {}, "versions": [{"version": "v1", "resources": [
            resource("pods", "Pod", "Namespaced"),
            resource("secrets", "Secret", "Namespaced"),
            resource("configmaps", "ConfigMap", "Namespaced"),
            resource("events", "Event", "Namespaced"),
            resource("services", "Service", "Namespaced"),
            resource("nodes", "Node", "Cluster"),
            resource("namespaces", "Namespace", "Cluster"),
        ]}]}
    ]});
    server.always(
        RouteMatch::get("/api"),
        FakeResponse::json(200, &core.to_string()),
    );
    let service_path = "/api/v1/namespaces/payments/services/api";
    server.always(
        RouteMatch::get(service_path),
        FakeResponse::json(
            200,
            &json!({
                "kind": "Service", "apiVersion": "v1",
                "metadata": {"name": "api", "namespace": "payments", "uid": "svc-uid"},
                "spec": {"ports": [
                    {"name": "http", "port": 80, "protocol": "TCP"},
                    {"name": "dns", "port": 53, "protocol": "UDP"},
                ]},
            })
            .to_string(),
        ),
    );

    let mut config = fixture.config(Some(CONTEXT));
    if let crate::live::PluginEnv::Fixed(vars) = &mut config.env {
        vars.push((
            "KD_WITNESS_ENV".to_string(),
            FORWARD_ENV_WITNESS.to_string(),
        ));
    }
    let host = start_live(config, &server);
    let services = kd_api::ResourceId::of("", "services");
    let kinds = host.kinds();
    wait_live(&host, |status| {
        status.connection.identity.is_confirmed() && kinds.load().get(services).is_some()
    });
    let service = ObjectKey::namespaced(Kind::Resource(services), "payments", "api");
    let mut seen: Vec<EventMessage> = Vec::new();

    // A request reads the Service once and runs nothing.
    send(
        &host,
        Command::RequestPortForward {
            object: service.clone(),
            remote_port: None,
            local_port: None,
        },
    );
    let Event::PortForwardConfirmation { request } =
        next_matching(&host, &mut seen, is_forward_answer)
    else {
        panic!("no dialog: {:?}", seen.last());
    };
    assert_eq!(request.context, CONTEXT);
    assert_eq!(request.identity, "jane");
    assert_eq!(request.object, service);
    assert_eq!(request.ports.len(), 1, "{:?}", request.ports);
    assert_eq!(request.ports[0].port, 80);
    assert_eq!(request.ports[0].name.as_deref(), Some("http"));
    let local = request.ports[0].local;
    assert!(local >= 1024, "{local}");
    assert!(!argv.exists(), "a request alone ran kubectl");
    assert_eq!(server.requests_to(service_path).len(), 1);

    // "Démarrer": kubectl runs, with the exact arguments and the resolved environment.
    let confirm = Command::ConfirmPortForward {
        request: request.request,
        remote_port: 80,
        local_port: local,
    };
    send(&host, confirm.clone());
    let started = next_matching(&host, &mut seen, is_forward_answer);
    assert!(
        matches!(started, Event::PortForwardStarted { request: number, .. } if number == request.request),
        "{started:?}"
    );
    assert!(
        host.wait_for(STEP, |status| status.forwards.first().is_some_and(|row| {
            row.state == kd_api::port_forward::ForwardState::Active && row.local_port == local
        })),
        "not active: {:?}",
        host.status().forwards
    );
    let words: Vec<String> = std::fs::read_to_string(&argv)
        .expect("argv")
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(
        words,
        vec![
            format!("--context={CONTEXT}"),
            "--namespace=payments".to_string(),
            "port-forward".to_string(),
            "--address=127.0.0.1".to_string(),
            "service/api".to_string(),
            format!("{local}:80"),
        ]
    );
    assert_eq!(
        std::fs::read_to_string(&env_file).expect("env").trim(),
        "set"
    );

    // The same "Démarrer" again is stale: no second kubectl.
    send(&host, confirm);
    let again = next_matching(&host, &mut seen, is_forward_answer);
    assert!(
        matches!(
            again,
            Event::PortForwardRejected {
                code: Code::ProtectedRequestStale,
                ..
            }
        ),
        "{again:?}"
    );
    assert_eq!(
        std::fs::read_to_string(&runs)
            .expect("runs")
            .lines()
            .count(),
        1
    );

    // The host goes away: the whole group goes with it.
    let numbers: Vec<u32> = std::fs::read_to_string(&pids)
        .expect("pids")
        .lines()
        .filter_map(|line| line.trim().parse().ok())
        .collect();
    assert_eq!(numbers.len(), 2, "{numbers:?}");
    drop(host);
    assert!(
        wait_until(Duration::from_secs(5), || numbers
            .iter()
            .all(|pid| !process_alive(*pid))),
        "kubectl or its grandchild outlived the host: {numbers:?}"
    );
    CAPTURING.store(false, Ordering::SeqCst);

    // One start line, one stop line; never the environment or the argument file.
    let logged = logs.lock().map(|buffer| buffer.clone()).unwrap_or_default();
    let logged =
        String::from_utf8_lossy(logged.get(logged_before..).unwrap_or_default()).into_owned();
    assert_eq!(
        logged.matches("port-forward started").count(),
        1,
        "{logged}"
    );
    assert_eq!(
        logged.matches("port-forward stopped").count(),
        1,
        "{logged}"
    );
    assert!(logged.contains("host_stopped"), "{logged}");
    assert!(!logged.contains("port-forward failed"), "{logged}");
    assert!(!logged.contains(FORWARD_ENV_WITNESS), "{logged}");
    assert!(!logged.contains(&argv.display().to_string()), "{logged}");
}
