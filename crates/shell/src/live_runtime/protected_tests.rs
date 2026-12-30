//! The protected actions of the live host over an in-process fake cluster
//! (`FakeApiServer`, the real auth layer, the real I/O thread), with a recording
//! terminal launcher: no window opens and no real kubectl runs; the port-forward test
//! runs a fake script.
//!
//! - Exec: the confirmation popup (the EKS context, the identity), the script written
//!   next to the test, `open -a Terminal` recorded. ("Afficher les valeurs" of a Secret
//!   has no popup: `secret_values_tests`.)
//! - Delete: nothing reaches the cluster before the button of its popup, then exactly
//!   one `DELETE` with the uid precondition (a second press sends nothing); the body of
//!   its answer is never read.
//! - Group delete: the same for every checked Pod, one `DELETE` each on its own path with
//!   its own uid, never one on the collection; one report, a refusal by reason.
//! - Group scale and stop: a list that changes under the popup, or a second press, changes
//!   nothing in what is sent; after "Arrêter" nothing leaves.
//! - Edit: a draft that changes nothing sends nothing; a change sends exactly one dry
//!   run (`dryRun=All&fieldValidation=Strict`), and only the button of its popup sends
//!   the one `PATCH` (`fieldValidation=Strict`), both `application/merge-patch+json`
//!   with the exact patch (the change, the uid and the resourceVersion read); a 409
//!   keeps the draft, a 403 gives the `kubectl auth can-i patch` command, a 422 its
//!   causes; one log line per request, never the draft. A Secret edit shows no value
//!   in an event or a log line.
//! - Scale and restart: no uid held sends nothing; the popup shows the replicas and the
//!   Argo CD note from the detail already read (no request); only its button sends the
//!   one `PATCH` (no query, `application/merge-patch+json`, the value and the uid shown);
//!   a restart carries the time of the host; a 403 gives the `kubectl auth can-i patch`
//!   command, a 409 and a 422 their codes; one log line per `PATCH`.
//! - Cordon, suspend and trigger: the popup shows the uid read by the detail (and the
//!   name of the Job of a trigger) and sends nothing; its button sends the one `PATCH`
//!   of `spec.unschedulable` or `spec.suspend` with that uid, or the read of the
//!   CronJob and the one `POST` of its Job (the template copied raw, the manual
//!   annotation, the owner); a 403 gives the `kubectl auth can-i` command (no namespace
//!   for a Node, `create jobs.batch` for a Job); one log line per write, never the
//!   template.
//! - Drain: the popup opens nothing; its button opens a terminal with the drain script
//!   (the exact kubectl line); the app sends no request for it.
//! - Port-forward: a request reads the object once and runs nothing; "Démarrer" runs
//!   the fake kubectl with the exact arguments and the resolved environment; its whole
//!   group dies with the host; one log line per start and stop. A lost one runs again with
//!   the same arguments, never against another cluster.

use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use base64::Engine as _;
use http::Method;
use kd_api::codes::param;
use kd_api::port_forward::ForwardState;
use kd_api::protected::{ExecShellChoice, ProtectedAction};
use kd_api::{Code, Command, Event, EventMessage, Generation, Kind, ObjectKey, UnixMillis};
use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use serde_json::{Value, json};

use super::tests::{Fixture, STEP, dataset_pods, pods_cluster, start_live, wait_live};
use crate::generation_of;
use crate::live::LiveHost;
use crate::settings::Platform;
use crate::terminal::{ExecConfig, LaunchCommand, LaunchResult, LauncherHandle, TerminalLauncher};

/// The context of the test: an EKS ARN with a static token.
pub(super) const CONTEXT: &str = "arn:aws:eks:eu-west-1:123456789012:cluster/payments";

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

pub(super) fn base64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

pub(super) fn send(host: &LiveHost, command: Command) {
    let generation: Generation = generation_of(&host.pods().load());
    host.send(generation, command).expect("command sent");
}

/// Reads events until one matches `wanted`; keeps every event read in `seen`.
pub(super) fn next_matching(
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

pub(super) fn is_protected_answer(event: &Event) -> bool {
    matches!(
        event,
        Event::ConfirmationRequired { .. }
            | Event::ConfirmationRejected { .. }
            | Event::ActionUnavailable { .. }
            | Event::ShellOpened { .. }
            | Event::ExecLaunched { .. }
            | Event::ExecCopied { .. }
            | Event::ExecUnavailable { .. }
            | Event::ExecFailed { .. }
            | Event::DeleteRequested { .. }
            | Event::DeleteFailed { .. }
            | Event::EditRejected { .. }
            | Event::EditApplied { .. }
            | Event::EditFailed { .. }
            | Event::WriteApplied { .. }
            | Event::WriteFailed { .. }
    )
}

/// Asks for `action`, checks the popup, presses its action button and returns the
/// answer.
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
    assert_eq!(request.identity, "jane");
    assert_eq!(request.action, action);
    send(
        host,
        Command::ConfirmProtectedAction {
            request: request.request,
        },
    );
    next_matching(host, seen, |event| {
        is_protected_answer(event) && !matches!(event, Event::ConfirmationRequired { .. })
    })
}

#[test]
fn exec_of_the_live_host_follows_the_plan() {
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

    let logged = logs.lock().map(|buffer| buffer.clone()).unwrap_or_default();
    assert!(
        !logged.is_empty(),
        "the host logged nothing: the capture does not work"
    );
}

/// A value in the answer to the delete: the body is dropped unread.
const DELETED_WITNESS: &str = "kd-witness-deleted-object-value";

#[test]
fn a_delete_reaches_the_cluster_only_after_the_button_of_its_popup() {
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

    // The request: the popup names the object and its uid; nothing is sent.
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
    assert_eq!(request.object, pod);
    assert_eq!(request.context, CONTEXT);
    assert_eq!(request.identity, "jane");
    let facts = request.delete.as_ref().expect("the delete facts");
    assert_eq!(facts.kind_name, "Pod");
    assert_eq!(facts.uid, uid);
    assert_eq!(deletes(), 0);

    // A press for another request number: stale, nothing sent.
    send(
        &host,
        Command::ConfirmProtectedAction {
            request: request.request + 100,
        },
    );
    let rejected = next_matching(&host, &mut seen, is_protected_answer);
    assert!(
        matches!(
            rejected,
            Event::ConfirmationRejected {
                code: Code::ProtectedRequestStale,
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

    // A new request and its button pressed twice at once: one DELETE, then
    // `DeleteRequested`; the second press is stale.
    send(&host, Command::RequestProtectedAction { action });
    let Event::ConfirmationRequired { request } =
        next_matching(&host, &mut seen, is_protected_answer)
    else {
        panic!("{:?}", seen.last());
    };
    for _ in 0..2 {
        send(
            &host,
            Command::ConfirmProtectedAction {
                request: request.request,
            },
        );
    }
    let requested = next_matching(&host, &mut seen, |event| {
        matches!(
            event,
            Event::DeleteRequested { .. } | Event::DeleteFailed { .. }
        )
    });
    let id = request.request;
    let second_is_stale = |event: &Event| {
        matches!(
            event,
            Event::ConfirmationRejected {
                request: rejected,
                code: Code::ProtectedRequestStale,
                ..
            } if *rejected == id
        )
    };
    if !seen.iter().any(|message| second_is_stale(&message.body)) {
        next_matching(&host, &mut seen, second_is_stale);
    }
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
    // no PATCH (a delete never edits).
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

/// A group delete: the popup lists the objects checked, nothing is sent before its button,
/// then each object gets the `DELETE` of a single action on its own path (never one on the
/// collection). The one refused keeps its check.
#[test]
fn a_group_delete_reaches_the_cluster_only_after_the_button_of_its_popup() {
    use kd_api::group::{GroupAction, GroupEnd};
    use kd_api::view::{CheckChange, TableId};

    let _turn = capture_turn();
    let logs = captured_logs();
    let logged_before = logs.lock().map(|buffer| buffer.len()).unwrap_or_default();
    CAPTURING.store(true, Ordering::SeqCst);
    let fixture = Fixture::new();
    let pods = dataset_pods(6);
    let text = |pod: &Value, path: &str| {
        pod.pointer(path)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let path_of =
        |namespace: &str, name: &str| format!("/api/v1/namespaces/{namespace}/pods/{name}");
    let server = pods_cluster("jane", &pods);
    let refused = &pods[2];
    for pod in &pods {
        let path = path_of(
            &text(pod, "/metadata/namespace"),
            &text(pod, "/metadata/name"),
        );
        let answer = if pod == refused {
            FakeResponse::kube_status(403, "Forbidden", "pods is forbidden")
        } else {
            let body = json!({"kind": "Pod", "apiVersion": "v1",
                "metadata": {"annotations": {"witness": DELETED_WITNESS}}});
            FakeResponse::json(200, &body.to_string())
        };
        server.always(RouteMatch::new(Method::DELETE, &path), answer);
    }
    let host = start_live(fixture.config(Some(CONTEXT)), &server);
    wait_live(&host, |status| {
        status.object_count(Kind::Pod) == pods.len() && status.connection.identity.is_confirmed()
    });
    let deletes = || {
        server
            .requests()
            .into_iter()
            .filter(|sent| sent.method == Method::DELETE)
            .collect::<Vec<_>>()
    };
    let mut seen: Vec<EventMessage> = Vec::new();
    send(
        &host,
        Command::CheckRows {
            table: TableId::Pods,
            serial: 1,
            change: CheckChange::Shown { checked: true },
        },
    );
    send(
        &host,
        Command::RequestGroupAction {
            table: TableId::Pods,
            action: GroupAction::Delete,
        },
    );
    let Event::GroupConfirmationRequired { confirmation } =
        next_matching(&host, &mut seen, is_group_answer)
    else {
        panic!("{:?}", seen.last());
    };
    assert_eq!(confirmation.context, CONTEXT);
    assert_eq!(confirmation.identity, "jane");
    assert_eq!(confirmation.objects.len(), 6);
    assert!(deletes().is_empty(), "nothing before the button");

    send(
        &host,
        Command::ConfirmGroupAction {
            request: confirmation.request,
        },
    );
    let Event::GroupFinished { report } = next_matching(&host, &mut seen, is_group_answer) else {
        panic!("{:?}", seen.last());
    };
    assert_eq!((report.total, report.accepted), (6, 5));
    assert_eq!(report.end, GroupEnd::Done);
    let [reason] = report.refused.as_slice() else {
        panic!("{:?}", report.refused);
    };
    assert_eq!(reason.code, Code::DeleteForbidden);
    let key = ObjectKey::namespaced(
        Kind::Pod,
        &text(refused, "/metadata/namespace"),
        &text(refused, "/metadata/name"),
    );
    assert_eq!(reason.objects, std::slice::from_ref(&key));
    assert!(
        reason
            .params
            .get(param::COMMAND)
            .is_some_and(|command| command.starts_with("kubectl auth can-i delete pods"))
    );
    // Only the refused one is still checked.
    let deadline = Instant::now() + STEP;
    loop {
        let checks = host.pods().load().checks.clone();
        if checks.keys.iter().eq([&key]) {
            break;
        }
        assert!(Instant::now() < deadline, "{checks:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
    host.shutdown().expect("host stops");
    CAPTURING.store(false, Ordering::SeqCst);

    // One DELETE per object of the popup, on its own path, with its uid.
    let sent = deletes();
    let mut got: Vec<(String, Value)> = sent
        .iter()
        .map(|sent| {
            assert!(sent.query_pairs().is_empty(), "{sent:?}");
            let body = serde_json::from_slice(&sent.body).unwrap_or(Value::Null);
            (sent.path.clone(), body)
        })
        .collect();
    let mut wanted: Vec<(String, Value)> = confirmation
        .objects
        .iter()
        .map(|object| {
            let namespace = object.namespace.as_deref().unwrap_or_default();
            let body = json!({"propagationPolicy": "Background",
                "preconditions": {"uid": object.uid}});
            (path_of(namespace, &object.name), body)
        })
        .collect();
    got.sort_by(|first, second| first.0.cmp(&second.0));
    wanted.sort_by(|first, second| first.0.cmp(&second.0));
    assert_eq!(got, wanted);
    assert!(server.unmatched().is_empty(), "no other request");
    assert!(
        !seen.iter().any(|message| matches!(
            message.body,
            Event::DeleteRequested { .. } | Event::DeleteFailed { .. }
        )),
        "no event per object"
    );

    // The log: one line per request, one at the start and one at the end, which name no
    // object, and no body anywhere.
    let logged = logs.lock().map(|buffer| buffer.clone()).unwrap_or_default();
    let logged =
        String::from_utf8_lossy(logged.get(logged_before..).unwrap_or_default()).into_owned();
    assert_eq!(logged.matches("delete answered").count(), 6);
    assert!(!logged.contains(DELETED_WITNESS));
    let group_lines: Vec<&str> = logged
        .lines()
        .filter(|line| line.contains("group started") || line.contains("group ended"))
        .collect();
    // The tests of the group host log their own groups meanwhile: this one is known by its
    // numbers.
    for numbers in ["count=6 skipped=0", "accepted=5 refused=1 not_sent=0"] {
        assert!(
            group_lines.iter().any(|line| line.contains(numbers)),
            "{group_lines:?}"
        );
    }
    for object in &confirmation.objects {
        assert!(
            group_lines
                .iter()
                .all(|line| !line.contains(&object.name) && !line.contains(&object.uid)),
            "{group_lines:?}"
        );
    }
}

/// Whether `event` answers a group: its popup, a refusal or its report.
fn is_group_answer(event: &Event) -> bool {
    matches!(
        event,
        Event::GroupConfirmationRequired { .. }
            | Event::GroupUnavailable { .. }
            | Event::GroupRejected { .. }
            | Event::GroupFinished { .. }
    )
}

/// Sends `command` with the generation of `table`, as the UI does.
fn send_to(host: &LiveHost, table: kd_api::TableId, command: Command) {
    let generation = match table {
        kd_api::TableId::Resources => generation_of(&host.kind_view().load().table),
        _ => generation_of(&host.pods().load()),
    };
    host.send(generation, command).expect("command sent");
}

/// Checks every row of `table`, asks for `action` and returns the popup.
fn ask_group(
    host: &LiveHost,
    seen: &mut Vec<EventMessage>,
    table: kd_api::TableId,
    action: kd_api::group::GroupAction,
) -> Box<kd_api::group::GroupConfirmation> {
    let change = kd_api::view::CheckChange::Shown { checked: true };
    send_to(
        host,
        table,
        Command::CheckRows {
            table,
            serial: 1,
            change,
        },
    );
    send(host, Command::RequestGroupAction { table, action });
    let answer = next_matching(host, seen, is_group_answer);
    let Event::GroupConfirmationRequired { confirmation } = answer else {
        panic!("{answer:?}");
    };
    confirmation
}

/// The list changes under the popup (a filter, no check left, another kind) and its button
/// is pressed twice: each object of the popup gets one `PATCH`, on its own path with the uid
/// shown, and nothing else goes. An object replaced meanwhile (409) is refused, one without
/// an answer is not.
#[test]
fn a_group_scale_sends_what_its_popup_showed_whatever_the_list_does_next() {
    use kd_api::TableId;
    use kd_api::group::{GroupAction, GroupEnd};
    use kd_api::view::CheckChange;
    use kd_core::live::TransportError;

    // Not while another test counts the log lines of its requests.
    let _turn = capture_turn();
    let server = pods_cluster("jane", &dataset_pods(1));
    let collection = "/apis/apps/v1/deployments";
    let name = |index: usize| format!("api-{index}");
    let uid = |index: usize| format!("0b7c1d4e-0000-4000-8000-{index:012x}");
    let path_of = |name: &str| format!("/apis/apps/v1/namespaces/payments/deployments/{name}");
    let columns: Vec<Value> = ["Name", "Ready"]
        .iter()
        .map(|name| json!({"name": name, "type": "string", "format": "", "priority": 0}))
        .collect();
    let rows: Vec<Value> = (0..7)
        .map(|index| {
            json!({"cells": [name(index), "1/1"], "object": {
                "kind": "PartialObjectMetadata", "apiVersion": "meta.k8s.io/v1",
                "metadata": {"name": name(index), "namespace": "payments", "uid": uid(index)}}})
        })
        .collect();
    let list = json!({"kind": "Table", "apiVersion": "meta.k8s.io/v1",
        "metadata": {"resourceVersion": "7"}, "columnDefinitions": columns, "rows": rows});
    server.always(
        RouteMatch::get(collection).query("watch", "true"),
        FakeResponse::watch().then_hang(),
    );
    server.always(
        RouteMatch::get(collection).query("limit", "500"),
        FakeResponse::json(200, &list.to_string()),
    );
    for index in 0..7 {
        let answer = match index {
            2 => FakeResponse::kube_status(409, "Conflict", "Precondition failed: UID"),
            5 => FakeResponse::fail(TransportError::ConnectionLost {
                server: "https://fake".to_string(),
                reason: "reset".to_string(),
            }),
            _ => FakeResponse::json(200, "{}"),
        };
        server.always(
            RouteMatch::new(Method::PATCH, &path_of(&name(index))),
            answer.delay(Duration::from_millis(20)),
        );
    }
    let fixture = Fixture::new();
    let host = start_live(fixture.config(Some(CONTEXT)), &server);
    let deployments = kd_api::ResourceId::of("apps", "deployments");
    let kinds = host.kinds();
    wait_live(&host, |status| {
        status.connection.identity.is_confirmed() && kinds.load().get(deployments).is_some()
    });
    send(&host, Command::OpenKind { kind: deployments });
    let deadline = Instant::now() + STEP;
    while host.kind_view().load().table.row_count() != 7 {
        assert!(Instant::now() < deadline, "the Deployments never came");
        std::thread::sleep(Duration::from_millis(10));
    }
    let mut seen: Vec<EventMessage> = Vec::new();
    let table = TableId::Resources;
    let popup = ask_group(&host, &mut seen, table, GroupAction::Scale { replicas: 2 });
    assert_eq!(popup.objects.len(), 7);
    assert!(writes(&server).is_empty(), "nothing before the button");

    send_to(
        &host,
        table,
        Command::SetFilter {
            table,
            text: "api-6".to_string(),
            words: Default::default(),
        },
    );
    send_to(
        &host,
        table,
        Command::CheckRows {
            table,
            serial: 2,
            change: CheckChange::Clear,
        },
    );
    let deadline = Instant::now() + STEP;
    loop {
        let table = host.kind_view().load().table.clone();
        if table.row_count() == 1 && table.checks.keys.is_empty() && table.checks.hidden == 0 {
            break;
        }
        assert!(Instant::now() < deadline, "the list never changed");
        std::thread::sleep(Duration::from_millis(10));
    }
    let services = kd_api::ResourceId::of("", "services");
    send(&host, Command::OpenKind { kind: services });
    let request = popup.request;
    send(&host, Command::ConfirmGroupAction { request });
    send(&host, Command::ConfirmGroupAction { request });
    let answer = next_matching(&host, &mut seen, is_group_answer);
    let Event::GroupFinished { report } = answer else {
        panic!("{answer:?}");
    };
    // Once the group is over, its popup is no longer pending.
    send(&host, Command::ConfirmGroupAction { request });
    let again = next_matching(&host, &mut seen, is_group_answer);
    assert!(
        matches!(
            again,
            Event::GroupRejected {
                code: Code::ProtectedRequestStale,
                ..
            }
        ),
        "{again:?}"
    );
    host.shutdown().expect("host stops");

    assert_eq!(
        (report.total, report.accepted, report.end),
        (7, 5, GroupEnd::Done)
    );
    let reasons: Vec<(Code, Vec<&str>)> = report
        .refused
        .iter()
        .map(|reason| {
            let names = reason.objects.iter().map(|key| key.name.as_str());
            (reason.code, names.collect())
        })
        .collect();
    assert_eq!(
        reasons,
        [
            (Code::ScaleConflict, vec!["api-2"]),
            (Code::ScaleNoAnswer, vec!["api-5"])
        ]
    );
    let mut sent: Vec<(Method, String, Value)> = writes(&server)
        .into_iter()
        .map(|sent| {
            let body = serde_json::from_slice(&sent.body).unwrap_or(Value::Null);
            (sent.method, sent.path, body)
        })
        .collect();
    sent.sort_by(|first, second| first.1.cmp(&second.1));
    let wanted: Vec<(Method, String, Value)> = popup
        .objects
        .iter()
        .map(|object| {
            let body = json!({"metadata": {"uid": object.uid}, "spec": {"replicas": 2}});
            (Method::PATCH, path_of(&object.name), body)
        })
        .collect();
    assert_eq!(sent, wanted);
}

/// "Arrêter" while four requests wait for their answer: they are the only ones the cluster
/// ever gets.
#[test]
fn a_stopped_group_sends_nothing_more() {
    use kd_api::TableId;
    use kd_api::group::{GROUP_IN_FLIGHT, GroupAction, GroupEnd};

    // Not while another test counts the log lines of its requests.
    let _turn = capture_turn();
    let pods = dataset_pods(12);
    let server = pods_cluster("jane", &pods);
    for pod in &pods {
        let text = |path: &str| pod.pointer(path).and_then(Value::as_str).unwrap_or("");
        let path = format!(
            "/api/v1/namespaces/{}/pods/{}",
            text("/metadata/namespace"),
            text("/metadata/name")
        );
        server.always(
            RouteMatch::new(Method::DELETE, &path),
            FakeResponse::json(200, "{}").delay(Duration::from_millis(400)),
        );
    }
    let fixture = Fixture::new();
    let host = start_live(fixture.config(Some(CONTEXT)), &server);
    wait_live(&host, |status| {
        status.object_count(Kind::Pod) == pods.len() && status.connection.identity.is_confirmed()
    });
    let mut seen: Vec<EventMessage> = Vec::new();
    let popup = ask_group(&host, &mut seen, TableId::Pods, GroupAction::Delete);
    let request = popup.request;
    send(&host, Command::ConfirmGroupAction { request });
    next_matching(&host, &mut seen, |event| {
        matches!(event, Event::GroupProgressed { .. })
    });
    send(&host, Command::StopGroupAction { request });
    let answer = next_matching(&host, &mut seen, is_group_answer);
    let Event::GroupFinished { report } = answer else {
        panic!("{answer:?}");
    };
    assert_eq!(report.end, GroupEnd::Stopped);
    assert_eq!(report.accepted as usize, GROUP_IN_FLIGHT);
    assert_eq!(report.not_sent.len(), pods.len() - GROUP_IN_FLIGHT);
    // The next command is handled after everything the group could still send.
    send(&host, Command::ConfirmGroupAction { request });
    next_matching(&host, &mut seen, is_group_answer);
    host.shutdown().expect("host stops");
    assert_eq!(writes(&server).len(), GROUP_IN_FLIGHT);
}

/// The new value an edit draft carries: never in a log line.
const DRAFT_WITNESS: &str = "kd-witness-edit-draft";

/// A live host over `server` (a Pod cluster that also serves `path`, an object of
/// `plural` read for its YAML tab), its identity confirmed and its kinds discovered.
fn edit_host(
    fixture: &Fixture,
    server: &kd_core::live::fake::FakeApiServer,
    plural: &str,
) -> LiveHost {
    let host = start_live(fixture.config(Some(CONTEXT)), server);
    let kind = kd_api::ResourceId::of("", plural);
    let kinds = host.kinds();
    wait_live(&host, |status| {
        status.connection.identity.is_confirmed() && kinds.load().get(kind).is_some()
    });
    host
}

/// Reads the YAML tab of `key` and returns its text.
fn yaml_text(host: &LiveHost, seen: &mut Vec<EventMessage>, key: &ObjectKey) -> String {
    send(host, Command::RequestYaml { key: key.clone() });
    let answer = next_matching(host, seen, |event| {
        matches!(event, Event::YamlReady { .. } | Event::YamlFailed { .. })
    });
    let Event::YamlReady { text, .. } = answer else {
        panic!("{answer:?}");
    };
    text.as_str().to_string()
}

/// Sends the draft `text` of `key` for review and returns the answer.
fn review(host: &LiveHost, seen: &mut Vec<EventMessage>, key: &ObjectKey, text: &str) -> Event {
    send(
        host,
        Command::ReviewEdit {
            object: key.clone(),
            draft: kd_api::EditDraft::new(text.to_string()),
        },
    );
    next_matching(host, seen, is_protected_answer)
}

/// The `PATCH` requests the server received.
fn patches(
    server: &kd_core::live::fake::FakeApiServer,
) -> Vec<kd_core::live::fake::RecordedRequest> {
    server
        .requests()
        .into_iter()
        .filter(|sent| sent.method == Method::PATCH)
        .collect()
}

#[test]
fn an_edit_reaches_the_cluster_only_after_the_button_of_its_popup() {
    let _turn = capture_turn();
    let logs = captured_logs();
    let logged_before = logs.lock().map(|buffer| buffer.len()).unwrap_or_default();
    CAPTURING.store(true, Ordering::SeqCst);
    let pods = dataset_pods(1);
    let server = pods_cluster("jane", &pods);
    let path = "/api/v1/namespaces/payments/configmaps/settings";
    let object = json!({
        "apiVersion": "v1", "kind": "ConfigMap",
        "metadata": {"name": "settings", "namespace": "payments", "uid": "cm-uid-1",
            "resourceVersion": "17", "managedFields": [{"manager": "kubectl"}]},
        "data": {"mode": "fast"},
    })
    .to_string();
    server.always(RouteMatch::get(path), FakeResponse::json(200, &object));
    let invalid = json!({
        "kind": "Status", "status": "Failure", "reason": "Invalid", "code": 422,
        "message": "ConfigMap \"settings\" is invalid: data[mode]: Invalid value",
        "details": {"causes": [{"reason": "FieldValueInvalid",
            "message": "Invalid value: must be short", "field": "data[mode]"}]},
    })
    .to_string();
    // The dry runs: three pass, then a 403, then a 422. The real PATCHes: a 200, then
    // a 409.
    let dry_run = RouteMatch::new(Method::PATCH, path).query("dryRun", "All");
    for _ in 0..3 {
        server.on(dry_run.clone(), FakeResponse::json(200, &object));
    }
    server.on(
        dry_run,
        FakeResponse::kube_status(403, "Forbidden", "configmaps \"settings\" is forbidden"),
    );
    server.on(
        RouteMatch::new(Method::PATCH, path).query("dryRun", "All"),
        FakeResponse::json(422, &invalid),
    );
    server.on(
        RouteMatch::new(Method::PATCH, path),
        FakeResponse::json(200, &object),
    );
    server.on(
        RouteMatch::new(Method::PATCH, path),
        FakeResponse::kube_status(409, "Conflict", "the object has been modified"),
    );
    let fixture = Fixture::new();
    let host = edit_host(&fixture, &server, "configmaps");
    let key = ObjectKey::namespaced(Kind::ConfigMap, "payments", "settings");
    let mut seen: Vec<EventMessage> = Vec::new();
    let text = yaml_text(&host, &mut seen, &key);
    assert!(text.contains("data:\n  mode: fast\n"), "{text}");
    assert!(!text.contains("managedFields"), "{text}");

    // No change: said, and nothing sent.
    let answer = review(&host, &mut seen, &key, &text);
    assert!(
        matches!(
            &answer,
            Event::EditRejected {
                code: Code::EditNoChange,
                ..
            }
        ),
        "{answer:?}"
    );
    assert!(patches(&server).is_empty());

    // A change: one dry run, then the popup with the changed path; nothing else.
    let draft = text.replace("mode: fast", &format!("mode: {DRAFT_WITNESS}"));
    let answer = review(&host, &mut seen, &key, &draft);
    let Event::ConfirmationRequired { request } = answer else {
        panic!("{answer:?}");
    };
    assert_eq!(request.context, CONTEXT);
    assert_eq!(request.identity, "jane");
    assert_eq!(
        request.action,
        ProtectedAction::Edit {
            object: key.clone()
        }
    );
    let facts = request.edit.as_ref().expect("the edit facts");
    assert_eq!(facts.kind_name, "ConfigMap");
    assert_eq!(facts.uid, "cm-uid-1");
    assert_eq!(facts.resource_version, "17");
    assert_eq!(facts.changes.len(), 1, "{:?}", facts.changes);
    assert_eq!(facts.changes[0].path, "data.mode");
    assert_eq!(facts.changes[0].before.as_deref(), Some("fast"));
    assert_eq!(facts.changes[0].after.as_deref(), Some(DRAFT_WITNESS));
    let body = format!(
        r#"{{"data":{{"mode":"{DRAFT_WITNESS}"}},"metadata":{{"resourceVersion":"17","uid":"cm-uid-1"}}}}"#
    );
    let check = |sent: &kd_core::live::fake::RecordedRequest, query: &str| {
        assert_eq!(sent.path, path);
        assert_eq!(sent.query.as_deref(), Some(query));
        assert_eq!(sent.accept(), Some("application/json"));
        assert_eq!(
            sent.headers
                .get("content-type")
                .and_then(|value| value.to_str().ok()),
            Some("application/merge-patch+json")
        );
        assert_eq!(String::from_utf8_lossy(&sent.body), body);
    };
    let sent = patches(&server);
    assert_eq!(sent.len(), 1, "{sent:?}");
    check(&sent[0], "dryRun=All&fieldValidation=Strict");

    // Cancelled, then the old request confirmed: stale, nothing sent.
    send(&host, Command::CancelProtectedAction);
    send(
        &host,
        Command::ConfirmProtectedAction {
            request: request.request,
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
    assert_eq!(patches(&server).len(), 1);

    // Reviewed again and confirmed: one dry run, then the one PATCH, then applied.
    let Event::ConfirmationRequired { request } = review(&host, &mut seen, &key, &draft) else {
        panic!("{:?}", seen.last());
    };
    send(
        &host,
        Command::ConfirmProtectedAction {
            request: request.request,
        },
    );
    let applied = next_matching(&host, &mut seen, is_protected_answer);
    assert_eq!(
        applied,
        Event::EditApplied {
            object: key.clone(),
            kind_name: "ConfigMap".to_string(),
        }
    );
    let sent = patches(&server);
    assert_eq!(sent.len(), 3, "{sent:?}");
    check(&sent[1], "dryRun=All&fieldValidation=Strict");
    check(&sent[2], "fieldValidation=Strict");

    // The object changed meanwhile: 409, the draft stays (nothing else is sent).
    let Event::ConfirmationRequired { request } = review(&host, &mut seen, &key, &draft) else {
        panic!("{:?}", seen.last());
    };
    send(
        &host,
        Command::ConfirmProtectedAction {
            request: request.request,
        },
    );
    let conflict = next_matching(&host, &mut seen, is_protected_answer);
    assert!(
        matches!(&conflict, Event::EditFailed { code: Code::EditConflict, params, .. }
            if params.get(param::NAME).map(String::as_str) == Some("settings")),
        "{conflict:?}"
    );
    assert_eq!(patches(&server).len(), 5);

    // A refused dry run: the can-i command and the user; no popup.
    let forbidden = review(&host, &mut seen, &key, &draft);
    let Event::EditRejected {
        code: Code::EditForbidden,
        params,
        ..
    } = &forbidden
    else {
        panic!("{forbidden:?}");
    };
    assert_eq!(
        params.get(param::COMMAND).map(String::as_str),
        Some(
            format!("kubectl auth can-i patch configmaps --namespace=payments --context={CONTEXT}")
                .as_str()
        )
    );
    assert_eq!(params.get(param::USER).map(String::as_str), Some("jane"));
    // An invalid change: the causes of the server.
    let invalid = review(&host, &mut seen, &key, &draft);
    let Event::EditRejected {
        code: Code::EditInvalid,
        causes,
        ..
    } = &invalid
    else {
        panic!("{invalid:?}");
    };
    assert_eq!(causes.len(), 1);
    assert_eq!(causes[0].field.as_deref(), Some("data[mode]"));
    let sent = patches(&server);
    assert_eq!(sent.len(), 7, "{sent:?}");
    for (index, sent) in sent.iter().enumerate() {
        let real = index == 2 || index == 4;
        let query = if real {
            "fieldValidation=Strict"
        } else {
            "dryRun=All&fieldValidation=Strict"
        };
        check(sent, query);
    }
    assert!(
        server
            .requests()
            .iter()
            .all(|sent| sent.method != Method::PUT),
        "never a PUT"
    );
    host.shutdown().expect("host stops");
    CAPTURING.store(false, Ordering::SeqCst);

    // One log line per PATCH, never the draft or the patch.
    let logged = logs.lock().map(|buffer| buffer.clone()).unwrap_or_default();
    let logged =
        String::from_utf8_lossy(logged.get(logged_before..).unwrap_or_default()).into_owned();
    assert_eq!(logged.matches("edit answered").count(), 7, "{logged}");
    assert!(!logged.contains(DRAFT_WITNESS), "{logged}");
}

/// A value of an annotation of the Deployment outside the allowlist: never in an event.
const WORKLOAD_WITNESS: &str = "kd-witness-workload-annotation";

#[test]
fn a_scale_and_a_restart_reach_the_cluster_only_after_the_button_of_their_popup() {
    let _turn = capture_turn();
    let logs = captured_logs();
    let logged_before = logs.lock().map(|buffer| buffer.len()).unwrap_or_default();
    CAPTURING.store(true, Ordering::SeqCst);
    let pods = dataset_pods(1);
    let server = pods_cluster("jane", &pods);
    let path = "/apis/apps/v1/namespaces/payments/deployments/api";
    let uid = "0b7c1d4e-0000-4000-8000-0000000000aa";
    let object = json!({
        "apiVersion": "apps/v1", "kind": "Deployment",
        "metadata": {"name": "api", "namespace": "payments", "uid": uid,
            "resourceVersion": "41",
            "annotations": {
                "argocd.argoproj.io/tracking-id": "shop:apps/Deployment:payments/api",
                "example.com/note": WORKLOAD_WITNESS}},
        "spec": {"replicas": 3},
    })
    .to_string();
    server.always(RouteMatch::get(path), FakeResponse::json(200, &object));
    let invalid = json!({
        "kind": "Status", "status": "Failure", "reason": "Invalid", "code": 422,
        "message": "Deployment.apps \"api\" is invalid: spec.replicas: Invalid value",
        "details": {"causes": [{"reason": "FieldValueInvalid",
            "message": "Invalid value: must be greater than or equal to 0",
            "field": "spec.replicas"}]},
    })
    .to_string();
    // The PATCHes in order: the scale and the restart pass, then a 403, a 409, a 422.
    let patch = || RouteMatch::new(Method::PATCH, path);
    server.on(patch(), FakeResponse::json(200, &object));
    server.on(patch(), FakeResponse::json(200, &object));
    server.on(
        patch(),
        FakeResponse::kube_status(403, "Forbidden", "deployments.apps \"api\" is forbidden"),
    );
    server.on(
        patch(),
        FakeResponse::kube_status(409, "Conflict", "Precondition failed: UID in precondition"),
    );
    server.on(patch(), FakeResponse::json(422, &invalid));
    let fixture = Fixture::new();
    let host = start_live(fixture.config(Some(CONTEXT)), &server);
    let deployments = kd_api::ResourceId::of("apps", "deployments");
    let kinds = host.kinds();
    wait_live(&host, |status| {
        status.connection.identity.is_confirmed() && kinds.load().get(deployments).is_some()
    });
    let key = ObjectKey::namespaced(Kind::Resource(deployments), "payments", "api");
    let scale = ProtectedAction::Scale {
        object: key.clone(),
        replicas: 5,
    };
    let restart = ProtectedAction::Restart {
        object: key.clone(),
    };
    let mut seen: Vec<EventMessage> = Vec::new();

    // Nothing read yet: the uid is unknown, no popup, nothing sent.
    send(
        &host,
        Command::RequestProtectedAction {
            action: scale.clone(),
        },
    );
    let unknown = next_matching(&host, &mut seen, is_protected_answer);
    assert!(
        matches!(
            unknown,
            Event::ActionUnavailable {
                code: Code::ProtectedUidUnknown,
                ..
            }
        ),
        "{unknown:?}"
    );
    assert!(patches(&server).is_empty());

    // The detail read once: the popup recalls "3 → 5" and the Argo CD Application,
    // and sends nothing.
    send(&host, Command::OpenDetail { key: key.clone() });
    next_matching(&host, &mut seen, |event| {
        matches!(event, Event::DetailUpdated { detail }
            if detail.key == key
                && detail.metadata.annotations.iter()
                    .any(|(name, _)| name == "argocd.argoproj.io/tracking-id"))
    });
    send(
        &host,
        Command::RequestProtectedAction {
            action: scale.clone(),
        },
    );
    let Event::ConfirmationRequired { request } =
        next_matching(&host, &mut seen, is_protected_answer)
    else {
        panic!("{:?}", seen.last());
    };
    assert_eq!(request.action, scale);
    assert_eq!(request.context, CONTEXT);
    assert_eq!(request.identity, "jane");
    let facts = request.write.as_ref().expect("the write facts");
    assert_eq!(facts.kind_name, "Deployment");
    assert_eq!(facts.uid, uid);
    assert_eq!(facts.replicas, Some(3));
    assert_eq!(
        facts.notes,
        [kd_api::protected::WriteNote::ArgoCd {
            application: Some("shop".to_string())
        }]
    );
    assert!(patches(&server).is_empty());

    // Cancelled, then the old request confirmed: stale, nothing sent.
    send(&host, Command::CancelProtectedAction);
    send(
        &host,
        Command::ConfirmProtectedAction {
            request: request.request,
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
    assert!(patches(&server).is_empty());

    let check = |sent: &kd_core::live::fake::RecordedRequest| {
        assert_eq!(sent.path, path);
        assert_eq!(sent.query, None);
        assert_eq!(sent.accept(), Some("application/json"));
        assert_eq!(
            sent.headers
                .get("content-type")
                .and_then(|value| value.to_str().ok()),
            Some("application/merge-patch+json")
        );
    };
    let scale_body = format!(r#"{{"metadata":{{"uid":"{uid}"}},"spec":{{"replicas":5}}}}"#);

    // Confirmed: the one PATCH of the replicas, with the uid shown.
    let applied = confirm(&host, &mut seen, scale.clone());
    assert_eq!(
        applied,
        Event::WriteApplied {
            action: scale.clone(),
            kind_name: "Deployment".to_string(),
            job: None,
        }
    );
    let sent = patches(&server);
    assert_eq!(sent.len(), 1, "{sent:?}");
    check(&sent[0]);
    assert_eq!(String::from_utf8_lossy(&sent[0].body), scale_body);

    // A restart: the annotation of the Pod template, the time of the host.
    let before = kd_core::workload::restart_time(crate::clock::system_now()).expect("a time");
    let applied = confirm(&host, &mut seen, restart.clone());
    let after = kd_core::workload::restart_time(crate::clock::system_now()).expect("a time");
    assert_eq!(
        applied,
        Event::WriteApplied {
            action: restart.clone(),
            kind_name: "Deployment".to_string(),
            job: None,
        }
    );
    let sent = patches(&server);
    assert_eq!(sent.len(), 2, "{sent:?}");
    check(&sent[1]);
    let body: Value = serde_json::from_slice(&sent[1].body).unwrap_or(Value::Null);
    let at = body
        .pointer("/spec/template/metadata/annotations/kubectl.kubernetes.io~1restartedAt")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    assert!(before <= at && at <= after, "{before} <= {at} <= {after}");
    assert_eq!(
        String::from_utf8_lossy(&sent[1].body),
        format!(
            r#"{{"metadata":{{"uid":"{uid}"}},"spec":{{"template":{{"metadata":{{"annotations":{{"kubectl.kubernetes.io/restartedAt":"{at}"}}}}}}}}}}"#
        )
    );

    // Refused: the can-i command and the user.
    let forbidden = confirm(&host, &mut seen, scale.clone());
    let Event::WriteFailed {
        code: Code::ScaleForbidden,
        params,
        ..
    } = &forbidden
    else {
        panic!("{forbidden:?}");
    };
    assert_eq!(
        params.get(param::COMMAND).map(String::as_str),
        Some(
            format!(
                "kubectl auth can-i patch deployments.apps --namespace=payments --context={CONTEXT}"
            )
            .as_str()
        )
    );
    assert_eq!(params.get(param::USER).map(String::as_str), Some("jane"));
    // A newer object of the same name: 409.
    let conflict = confirm(&host, &mut seen, restart.clone());
    assert!(
        matches!(&conflict, Event::WriteFailed { code: Code::RestartConflict, params, .. }
            if params.get(param::NAME).map(String::as_str) == Some("api")),
        "{conflict:?}"
    );
    // An invalid value: the causes of the server.
    let invalid = confirm(&host, &mut seen, scale.clone());
    let Event::WriteFailed {
        code: Code::ScaleInvalid,
        causes,
        ..
    } = &invalid
    else {
        panic!("{invalid:?}");
    };
    assert_eq!(causes.len(), 1);
    assert_eq!(causes[0].field.as_deref(), Some("spec.replicas"));
    host.shutdown().expect("host stops");
    CAPTURING.store(false, Ordering::SeqCst);

    // Five PATCHes in the whole run, each on that path; no PUT, no DELETE.
    let sent = patches(&server);
    assert_eq!(sent.len(), 5, "{sent:?}");
    for (index, sent) in sent.iter().enumerate() {
        check(sent);
        if index % 2 == 0 {
            assert_eq!(String::from_utf8_lossy(&sent.body), scale_body);
        }
    }
    assert!(
        server
            .requests()
            .iter()
            .all(|sent| sent.method != Method::PUT && sent.method != Method::DELETE),
        "nothing else changes the cluster"
    );

    // One log line per PATCH; no annotation outside the allowlist in an event.
    let logged = logs.lock().map(|buffer| buffer.clone()).unwrap_or_default();
    let logged =
        String::from_utf8_lossy(logged.get(logged_before..).unwrap_or_default()).into_owned();
    assert_eq!(logged.matches("write answered").count(), 5, "{logged}");
    assert!(!logged.contains(WORKLOAD_WITNESS), "{logged}");
    for message in &seen {
        assert!(!format!("{message:?}").contains(WORKLOAD_WITNESS));
    }
}

/// A value of the Job template of a CronJob: in the `POST` of its Job only.
const TEMPLATE_WITNESS: &str = "kd-witness-job-template";

/// The discovery of the fake cluster with the CronJobs and Jobs of `batch`.
fn serve_batch_discovery(server: &kd_core::live::fake::FakeApiServer) {
    let resource = |plural: &str, kind: &str| {
        json!({"resource": plural, "responseKind": {"kind": kind},
            "scope": "Namespaced", "verbs": ["get", "list", "watch"]})
    };
    let apis = json!({"kind": "APIGroupDiscoveryList", "items": [
        {"metadata": {"name": "apps"}, "versions": [
            {"version": "v1", "resources": [resource("deployments", "Deployment")]}]},
        {"metadata": {"name": "batch"}, "versions": [
            {"version": "v1", "resources": [
                resource("cronjobs", "CronJob"), resource("jobs", "Job")]}]},
    ]});
    server.always(
        RouteMatch::get("/apis"),
        FakeResponse::json(200, &apis.to_string()),
    );
}

/// Asks for `action` and returns its popup.
pub(super) fn ask(
    host: &LiveHost,
    seen: &mut Vec<EventMessage>,
    action: &ProtectedAction,
) -> Box<kd_api::protected::ConfirmationRequest> {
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
    assert_eq!(request.identity, "jane");
    assert_eq!(&request.action, action);
    request
}

/// Presses the action button of the popup `request` and returns the answer.
pub(super) fn press(host: &LiveHost, seen: &mut Vec<EventMessage>, request: u64) -> Event {
    send(host, Command::ConfirmProtectedAction { request });
    next_matching(host, seen, |event| {
        is_protected_answer(event) && !matches!(event, Event::ConfirmationRequired { .. })
    })
}

/// The requests that may change the cluster: every method but `GET`, except the
/// `SelfSubjectReview` of the identity (it changes nothing).
pub(super) fn writes(
    server: &kd_core::live::fake::FakeApiServer,
) -> Vec<kd_core::live::fake::RecordedRequest> {
    server
        .requests()
        .into_iter()
        .filter(|sent| {
            sent.method != Method::GET
                && sent.path != "/apis/authentication.k8s.io/v1/selfsubjectreviews"
        })
        .collect()
}

#[test]
fn a_cordon_a_suspend_and_a_trigger_reach_the_cluster_only_after_the_button_of_their_popup() {
    let _turn = capture_turn();
    let logs = captured_logs();
    let logged_before = logs.lock().map(|buffer| buffer.len()).unwrap_or_default();
    CAPTURING.store(true, Ordering::SeqCst);
    let pods = dataset_pods(1);
    let server = pods_cluster("jane", &pods);
    serve_batch_discovery(&server);
    let node_path = "/api/v1/nodes/worker-1";
    let node_uid = "0b7c1d4e-0000-4000-8000-0000000000b1";
    let node = json!({
        "apiVersion": "v1", "kind": "Node",
        "metadata": {"name": "worker-1", "uid": node_uid, "resourceVersion": "12",
            "creationTimestamp": "2026-12-01T08:00:00Z"},
        "spec": {},
    })
    .to_string();
    server.always(RouteMatch::get(node_path), FakeResponse::json(200, &node));
    let cron_path = "/apis/batch/v1/namespaces/payments/cronjobs/backup";
    let jobs_path = "/apis/batch/v1/namespaces/payments/jobs";
    let cron_uid = "0b7c1d4e-0000-4000-8000-0000000000c1";
    let template_spec = json!({
        "backoffLimit": 2,
        "template": {"spec": {"restartPolicy": "Never", "containers": [{
            "name": "backup", "image": "registry.example.com/backup:1.4",
            "env": [{"name": "MODE", "value": TEMPLATE_WITNESS}]}]}},
    });
    let cron_job = json!({
        "apiVersion": "batch/v1", "kind": "CronJob",
        "metadata": {"name": "backup", "namespace": "payments", "uid": cron_uid,
            "resourceVersion": "77", "creationTimestamp": "2026-12-01T08:00:00Z",
            "annotations": {"argocd.argoproj.io/tracking-id": "ops:batch/CronJob:payments/backup"}},
        "spec": {"schedule": "0 3 * * *", "suspend": false, "jobTemplate": {
            "metadata": {"labels": {"team": "data"},
                "annotations": {"example.com/owner": "data"}},
            "spec": template_spec,
        }},
    })
    .to_string();
    server.always(
        RouteMatch::get(cron_path),
        FakeResponse::json(200, &cron_job),
    );
    // In order: the cordon and the uncordon pass, then a 403; the suspend and the
    // resume pass; the first Job is created, the second is refused.
    let patch = |path: &str| RouteMatch::new(Method::PATCH, path);
    server.on(patch(node_path), FakeResponse::json(200, &node));
    server.on(patch(node_path), FakeResponse::json(200, &node));
    server.on(
        patch(node_path),
        FakeResponse::kube_status(403, "Forbidden", "nodes \"worker-1\" is forbidden"),
    );
    server.on(patch(cron_path), FakeResponse::json(200, &cron_job));
    server.on(patch(cron_path), FakeResponse::json(200, &cron_job));
    server.on(
        RouteMatch::post(jobs_path),
        FakeResponse::json(201, r#"{"kind":"Job","apiVersion":"batch/v1"}"#),
    );
    server.on(
        RouteMatch::post(jobs_path),
        FakeResponse::kube_status(403, "Forbidden", "jobs.batch is forbidden"),
    );
    let fixture = Fixture::new();
    let host = start_live(fixture.config(Some(CONTEXT)), &server);
    let nodes = kd_api::ResourceId::of("", "nodes");
    let cron_jobs = kd_api::ResourceId::of("batch", "cronjobs");
    let kinds = host.kinds();
    wait_live(&host, |status| {
        let kinds = kinds.load();
        status.connection.identity.is_confirmed()
            && kinds.get(nodes).is_some()
            && kinds.get(cron_jobs).is_some()
    });
    let node_key = ObjectKey::cluster(Kind::Resource(nodes), "worker-1");
    let cron_key = ObjectKey::namespaced(Kind::Resource(cron_jobs), "payments", "backup");
    let mut seen: Vec<EventMessage> = Vec::new();
    // The detail once the object is read: a first one comes before, without its date.
    let opened = |host: &LiveHost, seen: &mut Vec<EventMessage>, key: &ObjectKey| {
        send(host, Command::OpenDetail { key: key.clone() });
        next_matching(host, seen, |event| {
            matches!(event, Event::DetailUpdated { detail }
                if &detail.key == key && detail.metadata.created_at != UnixMillis::default())
        });
    };
    let check = |sent: &kd_core::live::fake::RecordedRequest, path: &str| {
        assert_eq!(
            (sent.method.clone(), sent.path.as_str()),
            (Method::PATCH, path)
        );
        assert_eq!(sent.query, None);
        assert_eq!(sent.accept(), Some("application/json"));
        assert_eq!(
            sent.headers
                .get("content-type")
                .and_then(|value| value.to_str().ok()),
            Some("application/merge-patch+json")
        );
    };

    // A cordon: the popup names the Node, its uid, no Job, and sends nothing.
    opened(&host, &mut seen, &node_key);
    let cordon = ProtectedAction::Cordon {
        object: node_key.clone(),
        unschedulable: true,
    };
    let popup = ask(&host, &mut seen, &cordon);
    let facts = popup.write.as_ref().expect("the write facts");
    assert_eq!(
        (facts.kind_name.as_str(), facts.uid.as_str(), &facts.job),
        ("Node", node_uid, &None)
    );
    assert!(facts.notes.is_empty() && facts.replicas.is_none());
    assert!(writes(&server).is_empty());
    let applied = press(&host, &mut seen, popup.request);
    assert_eq!(
        applied,
        Event::WriteApplied {
            action: cordon.clone(),
            kind_name: "Node".to_string(),
            job: None,
        }
    );
    let sent = writes(&server);
    assert_eq!(sent.len(), 1, "{sent:?}");
    check(&sent[0], node_path);
    assert_eq!(
        String::from_utf8_lossy(&sent[0].body),
        format!(r#"{{"metadata":{{"uid":"{node_uid}"}},"spec":{{"unschedulable":true}}}}"#)
    );
    // An uncordon: `false`.
    let uncordon = ProtectedAction::Cordon {
        object: node_key.clone(),
        unschedulable: false,
    };
    let popup = ask(&host, &mut seen, &uncordon);
    assert_eq!(writes(&server).len(), 1);
    press(&host, &mut seen, popup.request);
    let sent = writes(&server);
    assert_eq!(sent.len(), 2, "{sent:?}");
    check(&sent[1], node_path);
    assert_eq!(
        String::from_utf8_lossy(&sent[1].body),
        format!(r#"{{"metadata":{{"uid":"{node_uid}"}},"spec":{{"unschedulable":false}}}}"#)
    );
    // Refused: the can-i command of a cluster-scoped kind, and the user.
    let popup = ask(&host, &mut seen, &cordon);
    let forbidden = press(&host, &mut seen, popup.request);
    let Event::WriteFailed {
        code: Code::CordonForbidden,
        params,
        ..
    } = &forbidden
    else {
        panic!("{forbidden:?}");
    };
    assert_eq!(
        params.get(param::COMMAND).map(String::as_str),
        Some(format!("kubectl auth can-i patch nodes --context={CONTEXT}").as_str())
    );
    assert_eq!(params.get(param::USER).map(String::as_str), Some("jane"));
    assert_eq!(params.get(param::NAMESPACE), None);

    // A suspend: the CronJob, its uid and the Argo CD note.
    opened(&host, &mut seen, &cron_key);
    let suspend = ProtectedAction::Suspend {
        object: cron_key.clone(),
        suspend: true,
    };
    let popup = ask(&host, &mut seen, &suspend);
    let facts = popup.write.as_ref().expect("the write facts");
    assert_eq!(
        (facts.kind_name.as_str(), facts.uid.as_str(), &facts.job),
        ("CronJob", cron_uid, &None)
    );
    assert_eq!(
        facts.notes,
        [kd_api::protected::WriteNote::ArgoCd {
            application: Some("ops".to_string())
        }]
    );
    assert_eq!(writes(&server).len(), 3);
    let applied = press(&host, &mut seen, popup.request);
    assert_eq!(
        applied,
        Event::WriteApplied {
            action: suspend.clone(),
            kind_name: "CronJob".to_string(),
            job: None,
        }
    );
    let resume = ProtectedAction::Suspend {
        object: cron_key.clone(),
        suspend: false,
    };
    let popup = ask(&host, &mut seen, &resume);
    press(&host, &mut seen, popup.request);
    let sent = writes(&server);
    assert_eq!(sent.len(), 5, "{sent:?}");
    check(&sent[3], cron_path);
    check(&sent[4], cron_path);
    assert_eq!(
        String::from_utf8_lossy(&sent[3].body),
        format!(r#"{{"metadata":{{"uid":"{cron_uid}"}},"spec":{{"suspend":true}}}}"#)
    );
    assert_eq!(
        String::from_utf8_lossy(&sent[4].body),
        format!(r#"{{"metadata":{{"uid":"{cron_uid}"}},"spec":{{"suspend":false}}}}"#)
    );

    // A trigger: the popup names the Job (the clock of the host) and reads nothing.
    let trigger = ProtectedAction::Trigger {
        object: cron_key.clone(),
    };
    let reads_before = server.requests_to(cron_path).len();
    let popup = ask(&host, &mut seen, &trigger);
    let facts = popup.write.as_ref().expect("the write facts");
    let job = facts.job.clone().expect("the name of the Job");
    assert!(
        job.starts_with("backup-manual-") && job.len() <= 63,
        "{job}"
    );
    assert_eq!(facts.uid, cron_uid);
    assert!(facts.notes.is_empty());
    assert_eq!(server.requests_to(cron_path).len(), reads_before);
    assert_eq!(writes(&server).len(), 5);
    // Confirmed: one read of the CronJob, then the one POST of its Job.
    let applied = press(&host, &mut seen, popup.request);
    assert_eq!(
        applied,
        Event::WriteApplied {
            action: trigger.clone(),
            kind_name: "CronJob".to_string(),
            job: Some(job.clone()),
        }
    );
    let read = server.requests_to(cron_path);
    assert_eq!(read.len(), reads_before + 1, "{read:?}");
    let read = &read[reads_before];
    assert_eq!(
        (read.method.clone(), read.query.as_deref()),
        (Method::GET, None)
    );
    assert_eq!(read.accept(), Some("application/json"));
    let sent = writes(&server);
    assert_eq!(sent.len(), 6, "{sent:?}");
    let post = &sent[5];
    assert_eq!(
        (post.method.clone(), post.path.as_str()),
        (Method::POST, jobs_path)
    );
    assert_eq!(post.query, None);
    assert_eq!(post.accept(), Some("application/json"));
    assert_eq!(
        post.headers
            .get("content-type")
            .and_then(|value| value.to_str().ok()),
        Some("application/json")
    );
    let body: Value = serde_json::from_slice(&post.body).unwrap_or(Value::Null);
    assert_eq!(
        body,
        json!({
            "apiVersion": "batch/v1",
            "kind": "Job",
            "metadata": {
                "name": job,
                "annotations": {
                    "example.com/owner": "data",
                    "cronjob.kubernetes.io/instantiate": "manual",
                },
                "labels": {"team": "data"},
                "ownerReferences": [{
                    "apiVersion": "batch/v1", "kind": "CronJob", "name": "backup",
                    "uid": cron_uid, "controller": true,
                }],
            },
            "spec": template_spec,
        })
    );
    // Refused at the POST: the can-i command of the creation of a Job.
    let popup = ask(&host, &mut seen, &trigger);
    let forbidden = press(&host, &mut seen, popup.request);
    let Event::WriteFailed {
        code: Code::TriggerForbidden,
        params,
        ..
    } = &forbidden
    else {
        panic!("{forbidden:?}");
    };
    assert_eq!(
        params.get(param::COMMAND).map(String::as_str),
        Some(
            format!(
                "kubectl auth can-i create jobs.batch --namespace=payments --context={CONTEXT}"
            )
            .as_str()
        )
    );
    // The CronJob cannot be read: it says so, with the right to read it.
    server.on(
        RouteMatch::get(cron_path),
        FakeResponse::kube_status(403, "Forbidden", "no"),
    );
    let popup = ask(&host, &mut seen, &trigger);
    let unread = press(&host, &mut seen, popup.request);
    let Event::WriteFailed { code, params, .. } = &unread else {
        panic!("{unread:?}");
    };
    let command =
        format!("kubectl auth can-i get cronjobs.batch --namespace=payments --context={CONTEXT}");
    assert_eq!(
        (*code, params.get(param::COMMAND)),
        (Code::ReadForbidden, Some(&command))
    );
    host.shutdown().expect("host stops");
    CAPTURING.store(false, Ordering::SeqCst);

    // Seven writes in the whole run: five PATCHes, two POSTs of a Job; no PUT, no DELETE.
    let sent = writes(&server);
    assert_eq!(sent.len(), 7, "{sent:?}");
    assert!(sent.iter().all(|sent| sent.method == Method::PATCH
        || (sent.method == Method::POST && sent.path == jobs_path)));

    // One log line per answer, the read that was refused too; never the template of the Job.
    let logged = logs.lock().map(|buffer| buffer.clone()).unwrap_or_default();
    let logged =
        String::from_utf8_lossy(logged.get(logged_before..).unwrap_or_default()).into_owned();
    assert_eq!(logged.matches("write answered").count(), 8, "{logged}");
    for verb in ["cordon", "uncordon", "suspend", "resume", "trigger"] {
        assert!(
            logged.contains(&format!("action=\"{verb}\""))
                || logged.contains(&format!("action={verb}")),
            "{verb}: {logged}"
        );
    }
    assert!(!logged.contains(TEMPLATE_WITNESS), "{logged}");
}

#[test]
fn a_drain_runs_kubectl_drain_in_a_terminal_and_sends_nothing() {
    let _turn = capture_turn();
    let logs = captured_logs();
    let logged_before = logs.lock().map(|buffer| buffer.len()).unwrap_or_default();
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
    let server = pods_cluster("jane", &pods);
    let recorder = Arc::new(Recorder::default());
    let mut config = fixture.config(Some(CONTEXT));
    config.exec = ExecConfig {
        launcher: LauncherHandle(Arc::clone(&recorder) as Arc<dyn TerminalLauncher>),
        script_dir: Some(scripts.clone()),
        platform: Platform::MacOs,
    };
    let host = start_live(config, &server);
    let nodes = kd_api::ResourceId::of("", "nodes");
    let kinds = host.kinds();
    wait_live(&host, |status| {
        status.connection.identity.is_confirmed() && kinds.load().get(nodes).is_some()
    });
    let mut seen: Vec<EventMessage> = Vec::new();
    let node = ObjectKey::cluster(Kind::Resource(nodes), "worker-1");
    let drain = ProtectedAction::Drain {
        object: node.clone(),
        language: "fr".to_string(),
    };

    // The popup opens no terminal; its button opens one with the drain script.
    let popup = ask(&host, &mut seen, &drain);
    assert!(popup.write.is_none());
    assert!(
        recorder
            .launched
            .lock()
            .map(|list| list.is_empty())
            .unwrap_or(false)
    );
    let launched = press(&host, &mut seen, popup.request);
    assert!(
        matches!(&launched, Event::ExecLaunched { pod, container, terminal }
            if pod == &node && container.is_empty() && terminal == "Terminal"),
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
    assert!(
        script.contains(&format!(
            "'{}' '--context={CONTEXT}' 'drain' 'worker-1' '--ignore-daemonsets' '--delete-emptydir-data'",
            kubectl.display()
        )),
        "{script}"
    );
    assert!(script.contains("export KUBECONFIG='"), "{script}");
    // The header of the script is in the language of the request (French).
    let header = kd_catalog::Catalog::new(kd_catalog::Locale::Fr)
        .drain_script_texts("worker-1", CONTEXT)
        .header;
    let quoted = kd_core::exec_script::sh_quote_str(&header).expect("quoted");
    assert!(script.contains(&quoted), "{script}");
    let _ = std::fs::remove_file(&script_path);
    host.shutdown().expect("host stops");
    CAPTURING.store(false, Ordering::SeqCst);

    // The app sent nothing for the drain: no request to the Node, no write, no eviction.
    assert!(server.requests_to("/api/v1/nodes/worker-1").is_empty());
    assert!(writes(&server).is_empty(), "{:?}", writes(&server));

    // One log line names the drain, its context, its Node and its outcome; never the
    // script or the command.
    let logged = logs.lock().map(|buffer| buffer.clone()).unwrap_or_default();
    let logged =
        String::from_utf8_lossy(logged.get(logged_before..).unwrap_or_default()).into_owned();
    let lines: Vec<&str> = logged
        .lines()
        .filter(|line| line.contains("drain answered"))
        .collect();
    assert_eq!(lines.len(), 1, "{logged}");
    let line = lines[0];
    for (field, value) in [("action", "drain"), ("outcome", "launched")] {
        assert!(
            line.contains(&format!("{field}=\"{value}\""))
                || line.contains(&format!("{field}={value}")),
            "{field}: {line}"
        );
    }
    assert!(line.contains("node=worker-1"), "{line}");
    assert!(line.contains(&format!("context={CONTEXT}")), "{line}");
    for never in ["kubectl", "--ignore-daemonsets", "KUBECONFIG", "kd-drain"] {
        assert!(!line.contains(never), "{never}: {line}");
    }
}

/// A value of the Secret being edited: in base64 in its tab and its patch only.
const SECRET_EDIT_WITNESS: &str = "kd-witness-secret-edit";

#[test]
fn a_secret_edit_shows_no_value_in_an_event_or_a_log_line() {
    let _turn = capture_turn();
    let logs = captured_logs();
    let logged_before = logs.lock().map(|buffer| buffer.len()).unwrap_or_default();
    CAPTURING.store(true, Ordering::SeqCst);
    let pods = dataset_pods(1);
    let server = pods_cluster("jane", &pods);
    let path = "/api/v1/namespaces/payments/secrets/db";
    let old = base64(b"old-password");
    let new = base64(SECRET_EDIT_WITNESS.as_bytes());
    let object = json!({
        "apiVersion": "v1", "kind": "Secret",
        "metadata": {"name": "db", "namespace": "payments", "uid": "s-uid-1",
            "resourceVersion": "5"},
        "data": {"password": old}, "type": "Opaque",
    });
    server.always(
        RouteMatch::get(path).accept("application/json"),
        FakeResponse::json(200, &object.to_string()),
    );
    // The answers quote the value: a 422 first, then a dry run that passes, then the
    // PATCH whose answer is the Secret.
    let answered = json!({
        "apiVersion": "v1", "kind": "Secret",
        "metadata": {"name": "db", "namespace": "payments", "uid": "s-uid-1"},
        "data": {"password": new}, "stringData": {"password": SECRET_EDIT_WITNESS},
    })
    .to_string();
    let invalid = json!({
        "kind": "Status", "status": "Failure", "reason": "Invalid", "code": 422,
        "message": format!("Secret \"db\" is invalid: data[password]: {SECRET_EDIT_WITNESS}"),
        "details": {"causes": [{"reason": "FieldValueInvalid",
            "message": format!("Invalid value: {new}"), "field": "data[password]"}]},
    })
    .to_string();
    let dry_run = RouteMatch::new(Method::PATCH, path).query("dryRun", "All");
    server.on(dry_run.clone(), FakeResponse::json(422, &invalid));
    server.on(dry_run, FakeResponse::json(200, &answered));
    server.on(
        RouteMatch::new(Method::PATCH, path),
        FakeResponse::json(200, &answered),
    );
    let fixture = Fixture::new();
    let host = edit_host(&fixture, &server, "secrets");
    let key = ObjectKey::namespaced(Kind::Secret, "payments", "db");
    let mut seen: Vec<EventMessage> = Vec::new();
    let text = yaml_text(&host, &mut seen, &key);
    // The tab and the draft are the UI's: they leave `seen` before the checks below.
    seen.clear();
    let draft = text.replace(&old, &new);
    assert_ne!(draft, text, "{text}");

    let invalid = review(&host, &mut seen, &key, &draft);
    let Event::EditRejected {
        code: Code::EditInvalid,
        params,
        causes,
        ..
    } = &invalid
    else {
        panic!("{invalid:?}");
    };
    assert!(!params.contains_key(param::MESSAGE), "{params:?}");
    assert_eq!(causes.len(), 1);
    assert_eq!(causes[0].message, None);
    let Event::ConfirmationRequired { request } = review(&host, &mut seen, &key, &draft) else {
        panic!("{:?}", seen.last());
    };
    let facts = request.edit.as_ref().expect("the edit facts");
    assert_eq!(facts.changes.len(), 1);
    assert!(facts.changes[0].masked);
    assert_eq!(facts.changes[0].after, None);
    send(
        &host,
        Command::ConfirmProtectedAction {
            request: request.request,
        },
    );
    let applied = next_matching(&host, &mut seen, is_protected_answer);
    assert!(matches!(applied, Event::EditApplied { .. }), "{applied:?}");
    host.shutdown().expect("host stops");
    CAPTURING.store(false, Ordering::SeqCst);

    // The patch carried the value to the server, and only there.
    let sent = patches(&server);
    assert_eq!(sent.len(), 3, "{sent:?}");
    assert!(String::from_utf8_lossy(&sent[2].body).contains(&new));
    let logged = logs.lock().map(|buffer| buffer.clone()).unwrap_or_default();
    let logged =
        String::from_utf8_lossy(logged.get(logged_before..).unwrap_or_default()).into_owned();
    assert_eq!(logged.matches("edit answered").count(), 3, "{logged}");
    for form in [SECRET_EDIT_WITNESS, new.as_str()] {
        assert!(!logged.contains(form), "{logged}");
        for message in &seen {
            for text in [
                serde_json::to_string(message).unwrap_or_default(),
                format!("{message:?}"),
            ] {
                assert!(!text.contains(form), "{text}");
            }
        }
    }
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

/// A cluster that serves Services, and one Service with a TCP and a UDP port; the path of
/// that Service.
fn services_cluster() -> (FakeApiServer, &'static str) {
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
    (server, service_path)
}

/// Writes `script` as the fake `kubectl` of `fixture`.
fn set_kubectl(fixture: &Fixture, script: &str) {
    let kubectl = fixture.bin_dir().join("kubectl");
    std::fs::write(&kubectl, script).expect("fake kubectl");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&kubectl, std::fs::Permissions::from_mode(0o700))
            .expect("kubectl mode");
    }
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
    set_kubectl(
        &fixture,
        &format!(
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
    );

    let (server, service_path) = services_cluster();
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
    // From the drawer of a Service, the UI stamps its commands with the view of the
    // Services list: the generic browser counts its views apart, often ahead of the
    // engine. Such a request was once dropped as stale, without a word.
    let pods_view = generation_of(&host.pods().load());
    let browser_view = Generation {
        view_gen: pods_view.view_gen + 100,
        ..pods_view
    };

    // A request reads the Service once and runs nothing.
    host.send(
        browser_view,
        Command::RequestPortForward {
            object: service.clone(),
            remote_port: None,
            local_port: None,
        },
    )
    .expect("command sent");
    let Event::PortForwardConfirmation { request } =
        next_matching(&host, &mut seen, is_forward_answer)
    else {
        panic!("no popup: {:?}", seen.last());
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
    host.send(browser_view, confirm.clone())
        .expect("command sent");
    let started = next_matching(&host, &mut seen, is_forward_answer);
    assert!(
        matches!(started, Event::PortForwardStarted { request: number, .. } if number == request.request),
        "{started:?}"
    );
    assert!(
        host.wait_for(STEP, |status| status.forwards.first().is_some_and(|row| {
            row.state == ForwardState::Active && row.local_port == local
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

/// The kubeconfig of `fixture`, in a folder whose name holds a `:` (a `/` in the Finder).
pub(super) fn kubeconfig_with_a_colon(fixture: &Fixture) -> std::path::PathBuf {
    let folder = fixture.root().join("24:12");
    std::fs::create_dir_all(&folder).expect("a folder");
    let file = folder.join("config.yaml");
    std::fs::copy(&fixture.config(None).kubeconfig_flags[0], &file).expect("a copy");
    file
}

/// No `KUBECONFIG` can hold a path with a `:`: kubectl would forward a port of the cluster
/// of the default file. It never runs.
#[test]
fn a_forward_with_a_kubeconfig_path_that_no_list_can_hold_starts_no_kubectl() {
    let _turn = capture_turn();
    let fixture = Fixture::new();
    let ran = fixture.root().join("ran");
    set_kubectl(
        &fixture,
        &format!(
            "#!/bin/sh\n: > '{}'\nfor last; do :; done\n\
             printf 'Forwarding from 127.0.0.1:%s -> 80\\n' \"${{last%%:*}}\"\n\
             exec /bin/sleep 300\n",
            ran.display()
        ),
    );
    let (server, _) = services_cluster();
    let mut config = fixture.config(Some(CONTEXT));
    config.kubeconfig_flags = vec![kubeconfig_with_a_colon(&fixture)];
    let host = start_live(config, &server);
    let services = kd_api::ResourceId::of("", "services");
    let kinds = host.kinds();
    wait_live(&host, |status| {
        status.connection.identity.is_confirmed() && kinds.load().get(services).is_some()
    });
    let mut seen: Vec<EventMessage> = Vec::new();
    send(
        &host,
        Command::RequestPortForward {
            object: ObjectKey::namespaced(Kind::Resource(services), "payments", "api"),
            remote_port: None,
            local_port: None,
        },
    );
    let Event::PortForwardConfirmation { request } =
        next_matching(&host, &mut seen, is_forward_answer)
    else {
        panic!("no popup: {:?}", seen.last());
    };
    send(
        &host,
        Command::ConfirmPortForward {
            request: request.request,
            remote_port: 80,
            local_port: request.ports[0].local,
        },
    );
    next_matching(&host, &mut seen, is_forward_answer);
    host.wait_for(STEP, |status| {
        status
            .forwards
            .first()
            .is_some_and(|row| row.state != ForwardState::Starting)
    });
    let forwards = host.status().forwards;
    assert!(
        matches!(
            forwards.first().map(|row| &row.state),
            Some(ForwardState::Failed {
                code: Code::ExecInvalidArgument,
                ..
            })
        ),
        "{forwards:?}"
    );
    assert!(!ran.exists(), "kubectl ran");
    host.shutdown().expect("host stops");
}

/// Rule L8: after a quit the context still lists the forward used before, its pin with it,
/// and starts nothing; another context does not list it.
#[test]
fn a_forward_used_before_is_listed_after_a_restart_and_does_not_start() {
    let _turn = capture_turn();
    let fixture = Fixture::new();
    let runs = fixture.root().join("runs");
    set_kubectl(
        &fixture,
        &format!(
            "#!/bin/sh\n\
             printf 'run\\n' >> '{runs}'\n\
             for last; do :; done\n\
             printf 'Forwarding from 127.0.0.1:%s -> 80\\n' \"${{last%%:*}}\"\n\
             exec /bin/sleep 300\n",
            runs = runs.display(),
        ),
    );
    let (server, service_path) = services_cluster();
    let services = kd_api::ResourceId::of("", "services");
    let open = |context: &str| {
        let host = start_live(fixture.config(Some(context)), &server);
        let kinds = host.kinds();
        wait_live(&host, |status| {
            status.connection.identity.is_confirmed() && kinds.load().get(services).is_some()
        });
        host
    };
    let host = open(CONTEXT);
    assert!(host.status().saved_forwards.is_empty());
    let mut seen: Vec<EventMessage> = Vec::new();
    send(
        &host,
        Command::RequestPortForward {
            object: ObjectKey::namespaced(Kind::Resource(services), "payments", "api"),
            remote_port: Some(80),
            local_port: None,
        },
    );
    let Event::PortForwardConfirmation { request } =
        next_matching(&host, &mut seen, is_forward_answer)
    else {
        panic!("no popup: {:?}", seen.last());
    };
    let local = request.ports[0].local;
    send(
        &host,
        Command::ConfirmPortForward {
            request: request.request,
            remote_port: 80,
            local_port: local,
        },
    );
    assert!(host.wait_for(STEP, |status| !status.saved_forwards.is_empty()));
    let target = host.status().saved_forwards[0].target.clone();
    let pinned = true;
    send(&host, Command::PinSavedForward { target, pinned });
    assert!(host.wait_for(STEP, |status| status.saved_forwards[0].pinned));
    let listed = host.status().saved_forwards;
    drop(host);

    let reads = server.requests_to(service_path).len();
    let again = open(CONTEXT);
    let status = again.status();
    assert_eq!(status.saved_forwards, listed);
    assert_eq!(listed[0].local_port, local);
    assert!(status.forwards.is_empty(), "nothing starts by itself");
    drop(again);
    // Another context, of the same cluster and the same user.
    let other = open("token-context");
    assert!(other.status().saved_forwards.is_empty());
    drop(other);
    assert_eq!(server.requests_to(service_path).len(), reads, "nor is read");
    let runs = std::fs::read_to_string(&runs).expect("runs");
    assert_eq!(runs.lines().count(), 1);

    // On disk: one file, whose name does not tell the context, without the user nor the
    // address of the cluster.
    let files: Vec<std::path::PathBuf> = std::fs::read_dir(fixture.root().join("data/contexts"))
        .expect("contexts")
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.to_string_lossy().ends_with(".forwards.toml"))
        .collect();
    let [file] = files.as_slice() else {
        panic!("one file: {files:?}");
    };
    assert!(!file.to_string_lossy().contains(CONTEXT));
    let text = std::fs::read_to_string(file).expect("file");
    assert!(text.contains(CONTEXT));
    for never in ["jane", "https", "k8s.test", "kd-witness", "token"] {
        assert!(!text.contains(never), "{never}: {text}");
    }
}

/// Rule L8: a lost forward runs again by itself with the same arguments, on the same local
/// port; when the context leads to another cluster by then, it asks for a new "Démarrer".
#[test]
fn a_lost_forward_comes_back_by_itself() {
    // Its log lines must not mix with those another test counts.
    let _turn = capture_turn();
    // The fake kubectl loses its Pod when the file `lose` appears, and takes it away.
    let fixture = Fixture::new();
    let root = fixture.root().to_path_buf();
    let (runs, lose) = (root.join("runs"), root.join("lose"));
    set_kubectl(
        &fixture,
        &format!(
            "#!/bin/sh\n\
             printf '%s ' \"$@\" >> '{runs}'\n\
             printf '\\n' >> '{runs}'\n\
             for last; do :; done\n\
             printf 'Forwarding from 127.0.0.1:%s -> 80\\n' \"${{last%%:*}}\"\n\
             until [ -e '{lose}' ]; do /bin/sleep 0.05; done\n\
             /bin/rm '{lose}'\n\
             echo 'error: lost connection to pod' >&2\n\
             exit 1\n",
            runs = runs.display(),
            lose = lose.display(),
        ),
    );
    let (server, _) = services_cluster();
    let mut config = fixture.config(Some(CONTEXT));
    let kubeconfig = root.join("kubeconfig.yaml");
    let written = std::fs::read_to_string(&config.kubeconfig_flags[0]).expect("kubeconfig");
    std::fs::write(&kubeconfig, &written).expect("kubeconfig");
    config.kubeconfig_flags = vec![kubeconfig.clone()];
    let host = start_live(config, &server);
    let services = kd_api::ResourceId::of("", "services");
    let kinds = host.kinds();
    wait_live(&host, |status| {
        status.connection.identity.is_confirmed() && kinds.load().get(services).is_some()
    });
    let mut seen: Vec<EventMessage> = Vec::new();
    send(
        &host,
        Command::RequestPortForward {
            object: ObjectKey::namespaced(Kind::Resource(services), "payments", "api"),
            remote_port: None,
            local_port: None,
        },
    );
    let Event::PortForwardConfirmation { request } =
        next_matching(&host, &mut seen, is_forward_answer)
    else {
        panic!("no popup: {:?}", seen.last());
    };
    send(
        &host,
        Command::ConfirmPortForward {
            request: request.request,
            remote_port: 80,
            local_port: request.ports[0].local,
        },
    );
    let reaches = |wanted: &dyn Fn(&ForwardState) -> bool| {
        let reached = host.wait_for(STEP, |status| {
            status
                .forwards
                .first()
                .is_some_and(|row| wanted(&row.state))
        });
        assert!(reached, "{:?}", host.status().forwards);
    };
    let ran = || -> Vec<String> {
        let runs = std::fs::read_to_string(&runs).unwrap_or_default();
        runs.lines().map(str::to_string).collect()
    };
    reaches(&|state| *state == ForwardState::Active);

    std::fs::write(&lose, "").expect("lose");
    reaches(&|state| {
        matches!(
            state,
            ForwardState::Reconnecting { code: Code::PortForwardLostConnection, stderr, .. }
                if stderr.iter().any(|line| line.contains("lost connection"))
        )
    });
    reaches(&|state| *state == ForwardState::Active);
    let both = ran();
    assert_eq!(both.len(), 2, "{both:?}");
    assert_eq!(both[0], both[1]);

    // The context now leads elsewhere: nobody confirmed that.
    let moved = written.replace("server: https://", "server: https://moved.");
    assert_ne!(moved, written);
    std::fs::write(&kubeconfig, moved).expect("kubeconfig");
    std::fs::write(&lose, "").expect("lose");
    reaches(&|state| {
        matches!(
            state,
            ForwardState::Failed {
                code: Code::PortForwardChanged,
                ..
            }
        )
    });
    assert_eq!(ran().len(), 2);
}
