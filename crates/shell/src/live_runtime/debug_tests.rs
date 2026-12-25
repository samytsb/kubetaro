//! The debug shells over an in-process fake cluster (T7 to T12): the real host, its two
//! threads, the real protocol; the containers are scripts of the test.
//!
//! - Nothing is written before the button of the popup, then exactly one `PATCH`.
//! - The tab says each step, and each failure for what it is.
//! - The sign that keeps the container alive is shared by its shells, and stops with the last
//!   one, whatever ends it.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kd_api::debug_shell::{
    DEFAULT_IMAGE, DebugChoice, DebugContainer, DebugEnd, DebugRead, DebugShell, DebugStep,
};
use kd_api::pod_shell::{ShellEnd, ShellId, ShellState, ShellSummary, TerminalPoint};
use kd_api::protected::{ConfirmationRequest, ExecShellChoice, ProtectedAction};
use kd_api::{Command, Event, EventMessage, Kind, ObjectKey};
use kd_core::exec_stream::fake::{FakeContainer, FakeProgram, FromApp};
use kd_core::live::TransportError;
use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use serde_json::{Value, json};

use super::protected_tests::{
    CAPTURING, CONTEXT, capture_turn, captured_logs, next_matching, send,
};
use super::tests::{Fixture, STEP, dataset_pods, pods_cluster, start_live, wait_live};
use crate::live::LiveHost;
use crate::pod_shell::PodShells;

/// The debug container that ran before the test.
const OLD: &str = "debugger-old01";

/// What the cluster has: its Pod, whose debug containers the write adds to.
struct Node {
    pod: Value,
    /// The state given to a container just added; `None`: the Node says nothing of it yet.
    starts_as: Option<Value>,
}

/// A live host, its fake cluster of one Pod, and what the containers of this one saw.
struct Cluster {
    host: LiveHost,
    server: FakeApiServer,
    pod: ObjectKey,
    path: String,
    node: Arc<Mutex<Node>>,
    /// The lifelines attached now.
    held: Arc<AtomicUsize>,
    seen: Vec<EventMessage>,
    /// Dropped last: the folders of the host.
    _fixture: Fixture,
}

/// Waits until `ready` holds.
fn until(what: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + STEP;
    while !ready() {
        assert!(Instant::now() < deadline, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn running() -> Value {
    json!({"running": {"startedAt": "2026-12-25T10:00:00Z"}})
}

impl Cluster {
    fn new() -> Cluster {
        Cluster::with(|_, _| {})
    }

    /// The cluster, once `change` changed its answers. An answer given there for a route goes
    /// before the usual one.
    fn with(change: impl FnOnce(&FakeApiServer, &str)) -> Cluster {
        let fixture = Fixture::new();
        let pods = dataset_pods(1);
        let text = |name: &str| {
            pods[0]["metadata"][name]
                .as_str()
                .expect("text")
                .to_string()
        };
        let pod = ObjectKey::namespaced(Kind::Pod, &text("namespace"), &text("name"));
        let path = format!(
            "/api/v1/namespaces/{}/pods/{}",
            text("namespace"),
            text("name")
        );
        let server = pods_cluster("jane", &pods);
        change(&server, &path);
        let mut runs = pods[0].clone();
        runs["status"]["containerStatuses"] = json!([{"name": "app", "state": running()}]);
        let node = Arc::new(Mutex::new(Node {
            pod: runs,
            starts_as: Some(running()),
        }));
        let held = Arc::new(AtomicUsize::new(0));
        let reads = Arc::clone(&node);
        server.always(
            RouteMatch::get(&path),
            FakeResponse::computed(move |_| {
                let node = reads.lock().expect("the node");
                FakeResponse::json(200, &node.pod.to_string())
            }),
        );
        let writes = Arc::clone(&node);
        server.always(
            RouteMatch::new(http::Method::PATCH, &format!("{path}/ephemeralcontainers")),
            FakeResponse::computed(move |body| {
                let sent: Value = serde_json::from_slice(body).expect("JSON");
                let mut node = writes.lock().expect("the node");
                let added = sent["spec"]["ephemeralContainers"][0].clone();
                node.add(&added);
                FakeResponse::json(200, &node.pod.to_string())
            }),
        );
        server.always(
            RouteMatch::get(&format!("{path}/attach")),
            FakeResponse::exec(keeper(&held)),
        );
        server.always(
            RouteMatch::get(&format!("{path}/exec")),
            FakeResponse::exec(FakeProgram::shell()),
        );
        let host = start_live(fixture.config(Some(CONTEXT)), &server);
        wait_live(&host, |status| {
            status.object_count(Kind::Pod) == pods.len()
                && status.connection.identity.is_confirmed()
        });
        Cluster {
            host,
            server,
            pod,
            path,
            node,
            held,
            seen: Vec::new(),
            _fixture: fixture,
        }
    }

    fn node<R>(&self, change: impl FnOnce(&mut Node) -> R) -> R {
        change(&mut self.node.lock().expect("the node"))
    }

    fn shells(&self) -> PodShells {
        self.host.shells()
    }

    /// The popup of `shell`, once its Pod was read.
    fn popup(&mut self, shell: ExecShellChoice) -> ConfirmationRequest {
        let action = ProtectedAction::Exec {
            pod: self.pod.clone(),
            container: "app".to_string(),
            shell,
            language: "en".to_string(),
        };
        send(&self.host, Command::RequestProtectedAction { action });
        let read = next_matching(&self.host, &mut self.seen, |event| match event {
            Event::ConfirmationRequired { request } => request
                .exec
                .as_ref()
                .and_then(|exec| exec.debug.as_ref())
                .is_some_and(|debug| debug.pod != DebugRead::Waiting),
            _ => false,
        });
        match read {
            Event::ConfirmationRequired { request } => *request,
            event => panic!("{event:?}"),
        }
    }

    /// Presses the button `choice` of the popup; the number of the new tab.
    fn press(&self, request: &ConfirmationRequest, choice: DebugChoice) -> ShellId {
        let known: Vec<ShellId> = self.shells().list().iter().map(|shell| shell.id).collect();
        send(
            &self.host,
            Command::OpenDebugShell {
                request: request.request,
                choice,
            },
        );
        let new = || {
            let list = self.shells().list();
            let shell = list.iter().find(|shell| !known.contains(&shell.id))?;
            Some(shell.id)
        };
        until("a new tab", || new().is_some());
        new().expect("the new tab")
    }

    /// Adds a container with the default image, and opens a shell in it.
    fn open(&mut self) -> ShellId {
        let request = self.popup(ExecShellChoice::KubectlDebug);
        self.press(&request, add(DEFAULT_IMAGE))
    }

    fn summary(&self, id: ShellId) -> ShellSummary {
        let list = self.shells().list();
        list.into_iter().find(|s| s.id == id).expect("the shell")
    }

    fn wait_text(&self, id: ShellId, text: &str) {
        let from = TerminalPoint { line: 0, cell: 0 };
        let end = TerminalPoint {
            line: u64::MAX,
            cell: u16::MAX,
        };
        until(text, || self.shells().text(id, from, end).contains(text));
    }

    /// Waits for the end of `id` and returns it.
    fn end(&self, id: ShellId) -> ShellEnd {
        until("the end of the shell", || {
            matches!(self.summary(id).state, ShellState::Ended(_))
        });
        match self.summary(id).state {
            ShellState::Ended(end) => end,
            state => panic!("not ended: {state:?}"),
        }
    }

    /// The writes sent.
    fn patches(&self) -> Vec<Value> {
        let path = format!("{}/ephemeralcontainers", self.path);
        self.server
            .requests_to(&path)
            .iter()
            .map(|request| serde_json::from_slice(&request.body).expect("JSON"))
            .collect()
    }

    fn held(&self) -> usize {
        self.held.load(Ordering::SeqCst)
    }

    /// The container and the program of each exec sent.
    fn execs(&self) -> Vec<(String, String)> {
        self.server
            .requests_to(&format!("{}/exec", self.path))
            .iter()
            .map(|request| {
                let of = |name: &str| {
                    let pairs = request.query_pairs();
                    let pair = pairs.into_iter().find(|(key, _)| key == name);
                    pair.expect("a parameter").1
                };
                (of("container"), of("command"))
            })
            .collect()
    }
}

impl Node {
    fn add(&mut self, container: &Value) {
        let name = container["name"].clone();
        push(&mut self.pod["spec"]["ephemeralContainers"], container);
        if let Some(state) = self.starts_as.clone() {
            push(
                &mut self.pod["status"]["ephemeralContainerStatuses"],
                &json!({"name": name, "state": state}),
            );
        }
    }

    /// The Node says that every debug container of the Pod is in `state`.
    fn say(&mut self, state: &Value) {
        let containers = self.pod["spec"]["ephemeralContainers"].clone();
        let statuses = containers.as_array().expect("the containers").iter();
        self.pod["status"]["ephemeralContainerStatuses"] = statuses
            .map(|container| json!({"name": container["name"], "state": state}))
            .collect();
    }
}

fn push(list: &mut Value, item: &Value) {
    if list.is_null() {
        *list = json!([]);
    }
    list.as_array_mut().expect("a list").push(item.clone());
}

/// The main program of a debug container: `held` counts the ones a lifeline keeps alive.
fn keeper(held: &Arc<AtomicUsize>) -> FakeProgram {
    let held = Arc::clone(held);
    FakeProgram::new(move |mut container: FakeContainer| {
        let held = Arc::clone(&held);
        async move {
            held.fetch_add(1, Ordering::SeqCst);
            while let Some(said) = container.next().await {
                assert_eq!(said, FromApp::Bytes(b"\n".to_vec()));
            }
            held.fetch_sub(1, Ordering::SeqCst);
        }
    })
}

fn add(image: &str) -> DebugChoice {
    DebugChoice::Add {
        image: image.to_string(),
    }
}

#[test]
fn a_debug_shell_opens_beside_the_container_and_leaves_nothing_running() {
    let _turn = capture_turn();
    let logs = captured_logs();
    let logged_before = logs.lock().map(|buffer| buffer.len()).unwrap_or_default();
    CAPTURING.store(true, Ordering::SeqCst);
    let mut cluster = Cluster::new();
    let request = cluster.popup(ExecShellChoice::KubectlDebug);
    assert_eq!(request.context, CONTEXT);
    assert!(cluster.patches().is_empty(), "written before the button");

    let id = cluster.press(&request, add("alpine:3.20"));
    cluster.wait_text(id, "/ #");
    let shell = cluster.summary(id);
    assert_eq!(shell.state, ShellState::Open);
    assert_eq!(
        shell.debug,
        Some(DebugShell {
            target: "app".to_string(),
            image: "alpine:3.20".to_string(),
            restricted: false,
            ours: true,
        })
    );
    let patches = cluster.patches();
    assert_eq!(patches.len(), 1);
    let uid = cluster.node(|node| node.pod["metadata"]["uid"].clone());
    assert_eq!(patches[0]["metadata"]["uid"], uid);
    let added = &patches[0]["spec"]["ephemeralContainers"][0];
    assert_eq!(added["image"], "alpine:3.20");
    assert_eq!(added["targetContainerName"], "app");
    assert_eq!(added["name"], shell.container.as_str());
    assert_eq!(
        cluster.execs(),
        [(shell.container.clone(), "sh".to_string())]
    );

    // The shell answers, and the container is kept while it runs.
    cluster.shells().send(id, b"ls\r".to_vec());
    cluster.wait_text(id, "ls: not found");
    assert_eq!(cluster.held(), 1);
    cluster.shells().send(id, b"\x15exit\r".to_vec());
    cluster.shells().send(id, vec![0x04]);
    assert_eq!(cluster.end(id), ShellEnd::Exited { code: 0 });
    until("the end of the container", || cluster.held() == 0);

    CAPTURING.store(false, Ordering::SeqCst);
    let logged = logs.lock().map(|buffer| buffer.clone()).unwrap_or_default();
    let logged = String::from_utf8_lossy(&logged[logged_before..]).into_owned();
    let lines = |text: &str| logged.lines().filter(|line| line.contains(text)).count();
    for line in [
        "shell opening in the app",
        "debug container answered",
        "shell of the app ended",
    ] {
        assert_eq!(lines(line), 1, "{line}: {logged}");
    }
    // Neither the image the user typed, nor a word of the shell.
    for text in ["alpine:3.20", "/ #", "not found"] {
        assert!(!logged.contains(text), "{text}: {logged}");
    }
}

#[test]
fn the_tab_says_how_far_the_container_is() {
    let _turn = capture_turn();
    let mut cluster = Cluster::new();
    cluster.node(|node| node.starts_as = None);
    let id = cluster.open();
    until("the container is in the Pod", || {
        cluster.summary(id).state == ShellState::Starting(DebugStep::Starting)
    });
    // Closing the shell of the app counts as one that runs: it asks first (T6).
    assert_eq!(cluster.shells().running(), 1);
    assert!(cluster.execs().is_empty());
    cluster.node(|node| node.say(&running()));
    cluster.wait_text(id, "/ #");
    assert_eq!(cluster.patches().len(), 1);
}

#[test]
fn each_failure_of_the_start_is_said_in_the_tab() {
    let _turn = capture_turn();
    let mut cluster = Cluster::new();
    let waits = |reason: &str| json!({"waiting": {"reason": reason, "message": "no such host"}});
    let ended = |code: i32| json!({"terminated": {"exitCode": code, "reason": "Error"}});
    let image = || DEFAULT_IMAGE.to_string();
    for (state, expected) in [
        (
            waits("ErrImagePull"),
            DebugEnd::Image {
                image: image(),
                message: "no such host".to_string(),
            },
        ),
        (
            waits("CreateContainerConfigError"),
            DebugEnd::CannotStart {
                message: "no such host".to_string(),
            },
        ),
        (ended(127), DebugEnd::NoShell { image: image() }),
        (ended(3), DebugEnd::Stopped { code: 3 }),
    ] {
        cluster.node(|node| node.starts_as = Some(state));
        let id = cluster.open();
        assert_eq!(cluster.end(id), ShellEnd::Debug(expected));
        cluster.shells().close(id);
    }
    assert!(cluster.execs().is_empty());
    assert_eq!(cluster.held(), 0);
}

#[test]
fn a_refused_write_says_which_right_is_missing_and_how_to_check_it() {
    let _turn = capture_turn();
    let message = "pods \"api-0\" is forbidden: User \"jane\" cannot patch resource \
                   \"pods/ephemeralcontainers\" in API group \"\" in the namespace \"shop\"";
    let mut cluster = Cluster::with(|server, path| {
        server.on(
            RouteMatch::new(http::Method::PATCH, &format!("{path}/ephemeralcontainers")),
            FakeResponse::kube_status(403, "Forbidden", message),
        );
    });
    let id = cluster.open();
    let namespace = cluster.pod.namespace.clone().expect("a namespace");
    let ShellEnd::Debug(DebugEnd::Forbidden {
        verb,
        resource,
        message: said,
        command,
    }) = cluster.end(id)
    else {
        panic!("{:?}", cluster.summary(id));
    };
    assert_eq!(
        (verb.as_str(), resource.as_str(), said.as_str()),
        ("patch", "pods/ephemeralcontainers", message)
    );
    let command = command.expect("a command to copy");
    assert!(
        command.starts_with(&format!(
            "kubectl auth can-i patch pods --subresource=ephemeralcontainers \
             --namespace={namespace} --context="
        )),
        "{command}"
    );
}

#[test]
fn a_policy_is_answered_with_the_restricted_rights() {
    let _turn = capture_turn();
    let message = "pods \"api-0\" is forbidden: violates PodSecurity \"restricted:latest\"";
    let mut cluster = Cluster::with(|server, path| {
        server.on(
            RouteMatch::new(http::Method::PATCH, &format!("{path}/ephemeralcontainers")),
            FakeResponse::kube_status(403, "Forbidden", message),
        );
    });
    let id = cluster.open();
    assert_eq!(
        cluster.end(id),
        ShellEnd::Debug(DebugEnd::Policy {
            message: message.to_string(),
            restricted: false,
        })
    );
    let request = cluster.popup(ExecShellChoice::DebugRestricted);
    let id = cluster.press(&request, add(DEFAULT_IMAGE));
    cluster.wait_text(id, "/ #");
    assert!(cluster.summary(id).debug.is_some_and(|d| d.restricted));
    let patches = cluster.patches();
    let rights = &patches[1]["spec"]["ephemeralContainers"][0]["securityContext"];
    assert_eq!(rights["runAsNonRoot"], true);
    assert!(rights["runAsUser"].as_i64().is_some_and(|user| user > 0));
    assert_eq!(rights["capabilities"], json!({"drop": ["ALL"]}));
}

#[test]
fn a_second_shell_adds_nothing_and_the_container_lives_until_the_last_one() {
    let _turn = capture_turn();
    let mut cluster = Cluster::new();
    let first = cluster.open();
    cluster.wait_text(first, "/ #");
    let name = cluster.summary(first).container;

    let request = cluster.popup(ExecShellChoice::KubectlDebug);
    let debug = request.exec.and_then(|e| e.debug).expect("the facts");
    let running = &debug.ready().expect("the Pod").running;
    let container = DebugContainer {
        name: name.clone(),
        image: DEFAULT_IMAGE.to_string(),
    };
    assert_eq!(*running, [container]);
    let request = cluster.popup(ExecShellChoice::KubectlDebug);
    let enter = DebugChoice::Enter {
        container: name.clone(),
    };
    let second = cluster.press(&request, enter);
    cluster.wait_text(second, "/ #");
    assert_eq!(cluster.summary(second).container, name);
    assert!(cluster.summary(second).debug.is_some_and(|d| d.ours));
    assert_eq!(cluster.patches().len(), 1);
    assert_eq!(cluster.held(), 1, "one lifeline for both");

    cluster.shells().close(first);
    until("one shell", || cluster.shells().running() == 1);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(cluster.held(), 1, "the second shell still needs it");
    cluster.shells().close(second);
    until("the end of the container", || cluster.held() == 0);
}

#[test]
fn a_container_of_someone_else_is_neither_kept_nor_ended() {
    let _turn = capture_turn();
    let mut cluster = Cluster::new();
    cluster.node(|node| {
        node.add(&json!({"name": OLD, "image": "nicolaka/netshoot"}));
    });
    let request = cluster.popup(ExecShellChoice::KubectlDebug);
    let enter = DebugChoice::Enter {
        container: OLD.to_string(),
    };
    let id = cluster.press(&request, enter);
    cluster.wait_text(id, "/ #");
    assert_eq!(
        cluster.summary(id).debug,
        Some(DebugShell {
            target: "app".to_string(),
            image: "nicolaka/netshoot".to_string(),
            restricted: false,
            ours: false,
        })
    );
    assert!(cluster.patches().is_empty());
    let attached = cluster
        .server
        .requests_to(&format!("{}/attach", cluster.path));
    assert!(attached.is_empty());
}

#[test]
fn a_lost_connection_and_the_end_of_the_host_let_the_container_go() {
    let _turn = capture_turn();
    // The shell is cut without a last word, once.
    let mut cluster = Cluster::with(|server, path| {
        let cut = FakeProgram::new(|mut container: FakeContainer| async move {
            container.write(b"$ ").await;
            container.next().await;
        });
        server.on(
            RouteMatch::get(&format!("{path}/exec")),
            FakeResponse::exec(cut),
        );
    });
    let id = cluster.open();
    assert_eq!(cluster.end(id), ShellEnd::ConnectionLost);
    until("the end of the container", || cluster.held() == 0);

    let id = cluster.open();
    cluster.wait_text(id, "/ #");
    assert_eq!(cluster.held(), 1);
    // Another context, or quit.
    cluster.host.stop().expect("the host stops");
    until("the end of the second one", || cluster.held() == 0);
}

#[test]
fn closing_the_tab_stops_waiting() {
    let _turn = capture_turn();
    let mut cluster = Cluster::new();
    cluster.node(|node| node.starts_as = None);
    let id = cluster.open();
    until("the container is in the Pod", || {
        cluster.summary(id).state == ShellState::Starting(DebugStep::Starting)
    });
    cluster.shells().close(id);
    let reads = || cluster.server.requests_to(&cluster.path).len();
    let before = reads();
    std::thread::sleep(Duration::from_millis(1_500));
    assert!(reads() <= before + 1, "it still reads the Pod");
    cluster.node(|node| node.say(&running()));
    // Nobody holds it: its main program ends by itself.
    assert_eq!(cluster.held(), 0);
    assert!(cluster.execs().is_empty());
}

#[test]
fn a_pod_that_cannot_take_one_is_said_in_the_popup() {
    let _turn = capture_turn();
    let mut cluster = Cluster::new();
    cluster.node(|node| {
        node.pod["metadata"]["annotations"] = json!({"kubernetes.io/config.mirror": "1f2e"});
    });
    let read = |request: ConfirmationRequest| {
        let debug = request.exec.and_then(|exec| exec.debug);
        debug.expect("the facts").pod
    };
    let request = cluster.popup(ExecShellChoice::KubectlDebug);
    assert_eq!(read(request), DebugRead::Refused(DebugEnd::StaticPod));

    let mut cluster = Cluster::with(|server, path| {
        server.on(
            RouteMatch::get(path),
            FakeResponse::fail(TransportError::Unreachable {
                server: "fake".to_string(),
                reason: "refused".to_string(),
            }),
        );
    });
    let request = cluster.popup(ExecShellChoice::KubectlDebug);
    assert_eq!(read(request), DebugRead::Refused(DebugEnd::Unreachable));
}
