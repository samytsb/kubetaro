//! The shells of the panel over an in-process fake cluster: the real host, its two threads,
//! the real protocol, and a container that is a script of the test. No kubectl, no
//! terminal, no socket.
//!
//! - Nothing reaches `pods/exec` before the button of the popup, then exactly one request.
//! - What the program writes and what is typed are in no event and no log line; the log
//!   says one line when a shell opens and one when it ends (the tests take turns: they are
//!   counted).
//! - Every way to end is said in its tab; the tab stays until it is closed.
//! - Closing a tab, or stopping the host (another context, quit), hangs up on the program.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kd_api::pod_shell::{ShellEnd, ShellId, ShellState, TerminalPoint, TerminalSize};
use kd_api::protected::{ExecShellChoice, ProtectedAction};
use kd_api::{Command, Event, EventMessage, Kind, ObjectKey};
use kd_core::exec_stream::fake::{FakeContainer, FakeProgram, FromApp};
use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};

use super::protected_tests::{
    CAPTURING, CONTEXT, capture_turn, captured_logs, next_matching, send,
};
use super::tests::{Fixture, STEP, dataset_pods, pods_cluster, start_live, wait_live};
use crate::live::LiveHost;
use crate::pod_shell::PodShells;

/// A live host, the shells of its panel, and the Pod they are opened in.
struct Cluster {
    /// Dropped last: the folders of the host.
    _fixture: Fixture,
    host: LiveHost,
    server: FakeApiServer,
    pod: ObjectKey,
    path: String,
    seen: Vec<EventMessage>,
}

impl Cluster {
    /// The cluster of one Pod, whose exec is answered with `response`.
    fn new(response: FakeResponse) -> Cluster {
        let fixture = Fixture::new();
        let pods = dataset_pods(1);
        let text = |name: &str| {
            pods[0]["metadata"][name]
                .as_str()
                .expect("a name of the dataset")
                .to_string()
        };
        let pod = ObjectKey::namespaced(Kind::Pod, &text("namespace"), &text("name"));
        let path = format!(
            "/api/v1/namespaces/{}/pods/{}/exec",
            text("namespace"),
            text("name")
        );
        let server = pods_cluster("jane", &pods);
        server.always(RouteMatch::get(&path), response);
        let host = start_live(fixture.config(Some(CONTEXT)), &server);
        wait_live(&host, |status| {
            status.object_count(Kind::Pod) == pods.len()
                && status.connection.identity.is_confirmed()
        });
        Cluster {
            _fixture: fixture,
            host,
            server,
            pod,
            path,
            seen: Vec::new(),
        }
    }

    fn shells(&self) -> PodShells {
        self.host.shells()
    }

    /// Asks for a shell, checks that nothing left yet, and presses the button of its popup.
    fn open(&mut self) -> ShellId {
        let before = self.server.requests_to(&self.path).len();
        send(
            &self.host,
            Command::RequestProtectedAction {
                action: ProtectedAction::Exec {
                    pod: self.pod.clone(),
                    container: "app".to_string(),
                    shell: ExecShellChoice::Settings,
                    language: "en".to_string(),
                },
            },
        );
        let asked = next_matching(&self.host, &mut self.seen, |event| {
            matches!(event, Event::ConfirmationRequired { .. })
        });
        let Event::ConfirmationRequired { request } = asked else {
            unreachable!("matched above");
        };
        assert_eq!(request.context, CONTEXT);
        assert!(request.exec.as_ref().is_some_and(|facts| facts.in_app()));
        assert_eq!(self.server.requests_to(&self.path).len(), before);
        let known: Vec<ShellId> = self.shells().list().iter().map(|shell| shell.id).collect();
        send(
            &self.host,
            Command::OpenShell {
                request: request.request,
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

    fn state(&self, id: ShellId) -> Option<ShellState> {
        let list = self.shells().list();
        let shell = list.into_iter().find(|shell| shell.id == id)?;
        Some(shell.state)
    }

    /// All the terminal of `id` holds.
    fn text(&self, id: ShellId) -> String {
        let end = TerminalPoint {
            line: u64::MAX,
            cell: u16::MAX,
        };
        self.shells()
            .text(id, TerminalPoint { line: 0, cell: 0 }, end)
    }

    fn wait_text(&self, id: ShellId, text: &str) {
        until(text, || self.text(id).contains(text));
    }

    /// Waits for the end of `id` and returns it.
    fn end(&self, id: ShellId) -> ShellEnd {
        until("the end of the shell", || {
            matches!(self.state(id), Some(ShellState::Ended(_)))
        });
        match self.state(id) {
            Some(ShellState::Ended(end)) => end,
            state => panic!("not ended: {state:?}"),
        }
    }
}

/// Waits until `ready` holds.
fn until(what: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + STEP;
    while !ready() {
        assert!(Instant::now() < deadline, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// What the program of the test writes, and what is typed in it.
const SHOWN: &str = "kd-witness-shown-in-the-shell";
const TYPED: &str = "kd-witness-typed-in-the-shell";

#[test]
fn a_shell_opens_in_the_app_and_keeps_its_words_to_itself() {
    let _turn = capture_turn();
    let logs = captured_logs();
    let logged_before = logs.lock().map(|buffer| buffer.len()).unwrap_or_default();
    CAPTURING.store(true, Ordering::SeqCst);

    let program = FakeProgram::new(|mut container: FakeContainer| async move {
        container.write(SHOWN.as_bytes()).await;
        while let Some(said) = container.next().await {
            match said {
                FromApp::Bytes(bytes) if bytes == b"\x04" => return container.exit(3).await,
                FromApp::Bytes(bytes) => container.write(&bytes).await,
                FromApp::Resize(size) => {
                    let size = format!("[{}x{}]", size.cols, size.rows);
                    container.write(size.as_bytes()).await;
                }
            }
        }
    });
    let mut cluster = Cluster::new(FakeResponse::exec(program));
    let shells = cluster.shells();
    let woken = Arc::new(AtomicBool::new(false));
    let mark = Arc::clone(&woken);
    shells.watch(move || mark.store(true, Ordering::SeqCst));
    shells.resize(TerminalSize { cols: 90, rows: 20 });

    let id = cluster.open();
    cluster.wait_text(id, SHOWN);
    cluster.wait_text(id, "[90x20]");
    assert_eq!(cluster.state(id), Some(ShellState::Open));
    assert_eq!(shells.running(), 1);
    assert!(woken.load(Ordering::SeqCst));
    shells.send(id, TYPED.as_bytes().to_vec());
    cluster.wait_text(id, TYPED);
    shells.resize(TerminalSize {
        cols: 120,
        rows: 30,
    });
    cluster.wait_text(id, "[120x30]");
    let view = shells.view(id, None).expect("its screen");
    assert_eq!(view.lines.len(), 30);

    shells.send(id, vec![0x04]);
    assert_eq!(cluster.end(id), ShellEnd::Exited { code: 3 });
    assert_eq!(shells.running(), 0);
    // Its tab and its last screen stay until it is closed.
    assert!(cluster.text(id).contains(TYPED));
    shells.close(id);
    assert!(shells.list().is_empty());
    assert!(cluster.text(id).is_empty());
    assert_eq!(cluster.server.requests_to(&cluster.path).len(), 1);

    let Cluster { host, seen, .. } = cluster;
    let events = host.events();
    let mut said = format!("{seen:?} {:?} {:?}", host.status(), shells);
    while let Some(message) = events.recv_timeout(Duration::from_millis(1)) {
        said.push_str(&format!("{message:?}"));
    }
    host.shutdown().expect("the host stops");
    CAPTURING.store(false, Ordering::SeqCst);
    let logged = logs.lock().map(|buffer| buffer.clone()).unwrap_or_default();
    let logged = String::from_utf8_lossy(&logged[logged_before..]).into_owned();
    for secret in [SHOWN, TYPED, "[90x20]"] {
        assert!(!said.contains(secret), "in an event: {said}");
        assert!(!logged.contains(secret), "in a log line");
    }
    let lines = |text: &str| logged.lines().filter(|line| line.contains(text)).count();
    assert_eq!(lines("shell opening in the app"), 1, "{logged}");
    assert_eq!(lines("shell of the app ended"), 1, "{logged}");
}

#[test]
fn each_failure_is_said_in_the_tab_of_the_shell() {
    let _turn = capture_turn();
    let message = "pods \"api-0\" is forbidden: User \"jane\" cannot get resource \"pods/exec\"";
    let mut cluster = Cluster::new(FakeResponse::kube_status(403, "Forbidden", message));
    let id = cluster.open();
    assert_eq!(
        cluster.end(id),
        ShellEnd::Forbidden {
            message: message.to_string()
        }
    );

    // The connection is cut: no last word.
    let cut = FakeProgram::new(|mut container: FakeContainer| async move {
        container.write(b"$ ").await;
        container.next().await;
    });
    let mut cluster = Cluster::new(FakeResponse::exec(cut));
    let id = cluster.open();
    assert_eq!(cluster.end(id), ShellEnd::ConnectionLost);

    // The program is killed with its container.
    let killed = FakeProgram::new(|mut container: FakeContainer| async move {
        container.exit(137).await;
    });
    let mut cluster = Cluster::new(FakeResponse::exec(killed));
    let id = cluster.open();
    assert_eq!(cluster.end(id), ShellEnd::Killed);
}

#[test]
fn a_shell_ends_with_its_tab_and_with_the_host() {
    let _turn = capture_turn();
    let ended = Arc::new(Mutex::new(0));
    let count = Arc::clone(&ended);
    let program = FakeProgram::new(move |mut container: FakeContainer| {
        let count = Arc::clone(&count);
        async move {
            container.write(b"$ ").await;
            while container.next().await.is_some() {}
            *count.lock().expect("the count") += 1;
        }
    });
    let mut cluster = Cluster::new(FakeResponse::exec(program));
    let shells = cluster.shells();
    let hung_up = || *ended.lock().expect("the count");
    let first = cluster.open();
    let second = cluster.open();
    let third = cluster.open();
    for id in [first, second, third] {
        cluster.wait_text(id, "$");
    }
    // In the order they were opened, each with its own number.
    let order: Vec<ShellId> = shells.list().iter().map(|shell| shell.id).collect();
    assert_eq!(order, [first, second, third]);
    shells.close(second);
    until("the hang-up of the closed tab", || hung_up() == 1);
    assert_eq!(shells.running(), 2);

    cluster.host.stop().expect("the host stops");
    assert!(shells.list().is_empty());
    until("the hang-up of the others", || hung_up() == 3);
}
