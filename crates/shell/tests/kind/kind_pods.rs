//! What the app does inside the containers of a real cluster: a shell, a debug container, the
//! files of a Pod, the logs of a workload, and a port-forward that outlives its Pod.
//!
//! The image is the BusyBox of `tests/kind/tools.env`, whose `sh`, `ls`, `stat` and `tar` are
//! not the ones of a Debian.
//!
//! Opt-in: `KD_IT_KIND=1 KD_IT_TOOLS=plain` after `tests/kind/it.sh up` (see
//! `kind_support`); the cluster pulls the image.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use crate::kind_support;
use crate::kind_support::drive::{
    LONG, Session, apply, deployment, field, image, namespace, object, until, wants,
};
use crate::kind_support::kubectl;
use kd_api::debug_shell::{DebugChoice, DebugEnd, DebugRead};
use kd_api::pod_files::{CopyKind, CopyState, FileCopy, FileKind, Folder, FolderState};
use kd_api::pod_shell::{ShellEnd, ShellId, ShellState, TerminalPoint, TerminalSize};
use kd_api::port_forward::ForwardState;
use kd_api::protected::ExecShellChoice;
use kd_api::{Command, Event, Kind, ObjectKey, ProtectedAction};

/// Creates `namespace` and a Pod `box` whose container `main` serves `/work` over HTTP.
fn pod(ns: &str) -> ObjectKey {
    namespace(ns);
    apply(&format!(
        "apiVersion: v1\n\
         kind: Pod\n\
         metadata: {{name: box, namespace: {ns}}}\n\
         spec:\n\
         \x20 terminationGracePeriodSeconds: 0\n\
         \x20 containers:\n\
         \x20   - name: main\n\
         \x20     image: __IMAGE__\n\
         \x20     command: [sh, -c, 'mkdir -p /work/deep; echo first > /work/notes.txt; \
         echo \"it has a space\" > \"/work/deep/a name\"; ln -s notes.txt /work/link; \
         exec httpd -f -p 8080 -h /work']\n\
         \x20     ports: [{{containerPort: 8080}}]\n"
    ));
    kubectl(&[
        "-n",
        ns,
        "wait",
        "--for=condition=Ready",
        "pod/box",
        "--timeout=300s",
    ]);
    ObjectKey::namespaced(Kind::Pod, ns, "box")
}

fn exec(pod: &ObjectKey, shell: ExecShellChoice) -> ProtectedAction {
    ProtectedAction::Exec {
        pod: pod.clone(),
        container: "main".to_string(),
        shell,
        language: "en".to_string(),
    }
}

/// Sends `command`, and waits for the tab it opens.
fn open_tab(session: &mut Session, command: Command) -> ShellId {
    let shells = session.host.shells();
    let known: Vec<ShellId> = shells.list().iter().map(|shell| shell.id).collect();
    session.send(command);
    let answer = session.next("the answer", LONG, |event| {
        matches!(
            event,
            Event::ShellOpened { .. } | Event::ExecUnavailable { .. } | Event::ExecFailed { .. }
        )
    });
    assert!(matches!(answer, Event::ShellOpened { .. }), "{answer:?}");
    until("a new tab", LONG, || {
        let list = shells.list();
        let shell = list.iter().find(|shell| !known.contains(&shell.id))?;
        Some(shell.id)
    })
}

/// Sends `command`, and waits for the shell in its tab.
fn open(session: &mut Session, command: Command) -> ShellId {
    let id = open_tab(session, command);
    until("the shell", LONG, || {
        let list = session.host.shells().list();
        match &list.iter().find(|shell| shell.id == id)?.state {
            ShellState::Open => Some(id),
            ShellState::Ended(end) => panic!("the shell ended: {end:?}"),
            _ => None,
        }
    })
}

/// All the terminal of `id` holds.
fn text(session: &Session, id: ShellId) -> String {
    let start = TerminalPoint { line: 0, cell: 0 };
    let end = TerminalPoint {
        line: u64::MAX,
        cell: u16::MAX,
    };
    session.host.shells().text(id, start, end)
}

fn wait_text(session: &Session, id: ShellId, wanted: &str) {
    let deadline = Instant::now() + LONG;
    while !text(session, id).contains(wanted) {
        let list = session.host.shells().list();
        let state = list.into_iter().find(|shell| shell.id == id);
        let ended = state.as_ref().is_none_or(|shell| !shell.runs());
        assert!(
            !ended && Instant::now() < deadline,
            "no {wanted:?} ({state:?}) in:\n{}",
            text(session, id)
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn say(session: &Session, id: ShellId, line: &str) {
    let shells = session.host.shells();
    shells.send(id, format!("{line}\r").into_bytes());
}

fn end_of(session: &Session, id: ShellId) -> ShellEnd {
    until("the end of the shell", LONG, || {
        let list = session.host.shells().list();
        match list.into_iter().find(|shell| shell.id == id)?.state {
            ShellState::Ended(end) => Some(end),
            _ => None,
        }
    })
}

#[test]
fn a_shell_opens_in_a_container() {
    if !wants("a_shell_opens_in_a_container", "plain") {
        return;
    }
    const TYPED: &str = "kd-it-witness-typed-in-the-shell";
    let pod = pod("kd-it-shell");
    let mut session = Session::start();
    session.host.shells().resize(TerminalSize {
        cols: 100,
        rows: 30,
    });
    let popup = session.popup(exec(&pod, ExecShellChoice::Settings), |request| {
        request.exec.is_some()
    });
    let facts = popup.exec.as_ref().expect("the program");
    assert!(facts.in_app());
    let id = open(
        &mut session,
        Command::OpenShell {
            request: popup.request,
        },
    );
    // The answers are worked out by the shell: what is typed never holds them.
    say(
        &session,
        id,
        &format!("echo {TYPED} > /tmp/typed; echo sum=$((40+2))"),
    );
    wait_text(&session, id, "sum=42");
    let file = [
        "-n",
        "kd-it-shell",
        "exec",
        "box",
        "--",
        "cat",
        "/tmp/typed",
    ];
    assert_eq!(kubectl(&file).trim(), TYPED);

    // The program sees the size of the panel, and its changes.
    say(&session, id, "echo size=$(stty size | tr ' ' x)");
    wait_text(&session, id, "size=30x100");
    session
        .host
        .shells()
        .resize(TerminalSize { cols: 90, rows: 20 });
    say(&session, id, "sleep 1; echo size=$(stty size | tr ' ' x)");
    wait_text(&session, id, "size=20x90");

    say(&session, id, "exit 3");
    assert_eq!(end_of(&session, id), ShellEnd::Exited { code: 3 });
    session.end(&[TYPED]);
}

/// The popup of a debug container, once the Pod was read.
fn debug(session: &mut Session, pod: &ObjectKey, shell: ExecShellChoice) -> (u64, DebugRead) {
    let popup = session.popup(exec(pod, shell), |request| {
        let exec = request.exec.as_ref();
        let debug = exec.and_then(|exec| exec.debug.as_ref());
        debug.is_some_and(|debug| debug.pod != DebugRead::Waiting)
    });
    let facts = popup.exec.and_then(|exec| exec.debug).expect("its facts");
    (popup.request, facts.pod)
}

#[test]
fn a_debug_container_sees_the_processes_and_leaves() {
    let test = "a_debug_container_sees_the_processes_and_leaves";
    if !wants(test, "plain") {
        return;
    }
    let ns = "kd-it-debug";
    let pod = pod(ns);
    let mut session = Session::start();
    let add = |request| Command::OpenDebugShell {
        request,
        choice: DebugChoice::Add { image: image() },
    };

    let (request, read) = debug(&mut session, &pod, ExecShellChoice::KubectlDebug);
    let DebugRead::Ready(facts) = read else {
        panic!("{read:?}");
    };
    assert!(facts.joins && facts.running.is_empty());
    let first = open(&mut session, add(request));
    // The process of the container beside it.
    say(&session, first, "ps | grep 'htt[p]d'");
    wait_text(&session, first, "httpd -f -p 8080");
    let shells = session.host.shells();
    let name = shells.list()[0].container.clone();
    let states = "{.status.ephemeralContainerStatuses";
    let state = |name: &str, what: &str| {
        let path = format!("{states}[?(@.name==\"{name}\")].state.{what}}}");
        field(ns, "pod/box", &path)
    };
    assert!(!state(&name, "running.startedAt").is_empty());

    // While it runs, a second shell enters it: nothing more is added to the Pod.
    let (request, read) = debug(&mut session, &pod, ExecShellChoice::KubectlDebug);
    let DebugRead::Ready(facts) = read else {
        panic!("{read:?}");
    };
    assert_eq!(facts.running.len(), 1);
    assert_eq!(facts.running[0].name, name);
    let second = open(
        &mut session,
        Command::OpenDebugShell {
            request,
            choice: DebugChoice::Enter {
                container: name.clone(),
            },
        },
    );
    say(&session, second, "echo entered=$((1+1))");
    wait_text(&session, second, "entered=2");
    say(&session, second, "exit");
    assert_eq!(end_of(&session, second), ShellEnd::Exited { code: 0 });

    // The container ends with the shell that added it.
    say(&session, first, "exit");
    assert_eq!(end_of(&session, first), ShellEnd::Exited { code: 0 });
    until("the end of the container", LONG, || {
        (!state(&name, "terminated.finishedAt").is_empty()).then_some(())
    });

    session.end(&[]);
}

#[test]
fn a_strict_namespace_takes_the_restricted_debug_container_only() {
    let test = "a_strict_namespace_takes_the_restricted_debug_container_only";
    if !wants(test, "plain") {
        return;
    }
    let ns = "kd-it-strict";
    namespace(ns);
    let label = "pod-security.kubernetes.io/enforce=restricted";
    kubectl(&["label", "namespace", ns, label]);
    apply(&format!(
        "apiVersion: v1\n\
         kind: Pod\n\
         metadata: {{name: box, namespace: {ns}}}\n\
         spec:\n\
         \x20 terminationGracePeriodSeconds: 0\n\
         \x20 securityContext:\n\
         \x20   {{runAsNonRoot: true, runAsUser: 1234, seccompProfile: {{type: RuntimeDefault}}}}\n\
         \x20 containers:\n\
         \x20   - name: main\n\
         \x20     image: __IMAGE__\n\
         \x20     command: [sleep, '86400']\n\
         \x20     securityContext:\n\
         \x20       {{allowPrivilegeEscalation: false, capabilities: {{drop: [ALL]}}}}\n"
    ));
    kubectl(&[
        "-n",
        ns,
        "wait",
        "--for=condition=Ready",
        "pod/box",
        "--timeout=300s",
    ]);
    let pod = ObjectKey::namespaced(Kind::Pod, ns, "box");
    let mut session = Session::start();
    let add = |request| Command::OpenDebugShell {
        request,
        choice: DebugChoice::Add { image: image() },
    };

    // The policy refuses the usual one, and the tab says that it is a policy.
    let (request, _) = debug(&mut session, &pod, ExecShellChoice::KubectlDebug);
    let refused = open_tab(&mut session, add(request));
    let end = end_of(&session, refused);
    assert!(
        matches!(
            end,
            ShellEnd::Debug(DebugEnd::Policy {
                restricted: false,
                ..
            })
        ),
        "{end:?}"
    );

    let (request, read) = debug(&mut session, &pod, ExecShellChoice::DebugRestricted);
    let DebugRead::Ready(facts) = read else {
        panic!("{read:?}");
    };
    let id = open(&mut session, add(request));
    say(&session, id, "echo user=$(id -u).");
    wait_text(&session, id, &format!("user={}.", facts.user));
    say(&session, id, "exit");
    assert_eq!(end_of(&session, id), ShellEnd::Exited { code: 0 });
    session.end(&[]);
}

/// The folder on screen, once it was read.
fn folder(session: &Session, pod: &ObjectKey, path: &str) -> Folder {
    let files = session.host.files();
    files.open(pod, "main", path);
    let state = until("the folder", LONG, || {
        let view = files.folder()?;
        (view.path == path && view.state != FolderState::Reading).then_some(view.state)
    });
    match state {
        FolderState::Read(folder) => (*folder).clone(),
        other => panic!("{path} is not read: {other:?}"),
    }
}

/// The copy that runs, once it ended well.
fn copied(session: &Session) -> FileCopy {
    let files = session.host.files();
    let copy = until("the end of the copy", LONG, || {
        files.copy().filter(|copy| copy.state != CopyState::Running)
    });
    assert!(matches!(copy.state, CopyState::Done(_)), "{:?}", copy.state);
    files.close();
    copy
}

#[test]
fn the_files_of_a_pod_come_and_go() {
    if !wants("the_files_of_a_pod_come_and_go", "plain") {
        return;
    }
    const CONTENT: &str = "kd-it-witness-in-a-file-of-the-pod";
    let ns = "kd-it-files";
    let pod = pod(ns);
    let mut session = Session::start();
    let files = session.host.files();

    let read = folder(&session, &pod, "/work");
    let mut names: Vec<&str> = read.entries.iter().map(|entry| &*entry.name).collect();
    names.sort_unstable();
    assert_eq!(names, ["deep", "link", "notes.txt"]);
    assert!(read.tar && read.writable && !read.more);
    let entry = |name: &str| {
        let mut entries = read.entries.iter();
        entries.find(|entry| entry.name == name).expect("an entry")
    };
    assert!(entry("deep").opens());
    assert_eq!(entry("notes.txt").file_size(), Some(6));
    assert_eq!(entry("notes.txt").owner, "root");
    assert!(matches!(&entry("link").kind, FileKind::Link { target, .. } if target == "notes.txt"));

    // A file with every byte, in several pieces, and back.
    let here = tempfile::tempdir().expect("a folder");
    let mut bytes: Vec<u8> = CONTENT.as_bytes().to_vec();
    bytes.extend((0..3_000_000u32).map(|at| (at.wrapping_mul(2_654_435_761) >> 24) as u8));
    let source = here.path().join("sent.bin");
    std::fs::write(&source, &bytes).expect("a file");
    let file = files.prepare(&source).expect("a file to send");
    let facts = files.prepared(file).expect("what the popup says");
    assert_eq!(facts.path, "/work/sent.bin");
    assert_eq!((facts.size, facts.replaces), (bytes.len() as u64, false));
    let send = ProtectedAction::SendFile {
        pod: pod.clone(),
        container: "main".to_string(),
        file,
    };
    let popup = session.popup(send, |_| true);
    let answer = session.press(popup.request);
    assert!(matches!(answer, Event::FileSending { .. }), "{answer:?}");
    copied(&session);
    let size = [
        "-n",
        ns,
        "exec",
        "box",
        "--",
        "stat",
        "-c",
        "%s",
        "/work/sent.bin",
    ];
    assert_eq!(kubectl(&size).trim(), bytes.len().to_string());

    let read = folder(&session, &pod, "/work");
    assert!(read.entries.iter().any(|entry| entry.name == "sent.bin"));
    let back = here.path().join("back");
    std::fs::create_dir(&back).expect("a folder");
    files.download(Some("sent.bin"), CopyKind::File, back.clone());
    let copy = copied(&session);
    let CopyState::Done(done) = copy.state else {
        unreachable!("checked above");
    };
    assert_eq!(done.place, Some(back.join("sent.bin")));
    let got = std::fs::read(back.join("sent.bin")).expect("the file");
    assert!(got == bytes, "{} bytes of {}", got.len(), bytes.len());

    // A folder, with its names and its links.
    files.download(Some("deep"), CopyKind::Folder, back.clone());
    copied(&session);
    let deep = std::fs::read_to_string(back.join("deep/a name")).expect("the file");
    assert_eq!(deep, "it has a space\n");
    session.end(&[CONTENT]);
}

/// Creates a Deployment whose Pods say their name, every second, and serve it over HTTP.
fn talking(ns: &str, name: &str, replicas: u32) {
    apply(&format!(
        "apiVersion: apps/v1\n\
         kind: Deployment\n\
         metadata: {{name: {name}, namespace: {ns}}}\n\
         spec:\n\
         \x20 replicas: {replicas}\n\
         \x20 selector: {{matchLabels: {{app: {name}}}}}\n\
         \x20 template:\n\
         \x20   metadata: {{labels: {{app: {name}}}}}\n\
         \x20   spec:\n\
         \x20     terminationGracePeriodSeconds: 0\n\
         \x20     containers:\n\
         \x20       - name: main\n\
         \x20         image: __IMAGE__\n\
         \x20         command: [sh, -c, 'mkdir /www; hostname > /www/index.html; \
         httpd -p 8080 -h /www; while :; do echo \"I am $(hostname)\"; sleep 1; done']\n\
         \x20         readinessProbe: {{httpGet: {{port: 8080, path: /}}}}\n\
         \x20         ports: [{{name: http, containerPort: 8080}}]\n"
    ));
    let what = format!("deployment/{name}");
    kubectl(&["-n", ns, "rollout", "status", &what, "--timeout=300s"]);
}

/// The names of the Pods of a Deployment made by [`talking`] that are not leaving.
fn pods_of(ns: &str, name: &str) -> Vec<String> {
    let label = format!("app={name}");
    let output = "go-template={{range .items}}{{if not .metadata.deletionTimestamp}}\
                  {{.metadata.name}} {{end}}{{end}}";
    let listed = kubectl(&["-n", ns, "get", "pods", "-l", &label, "-o", output]);
    listed.split_whitespace().map(str::to_string).collect()
}

#[test]
fn the_logs_of_a_workload_follow_its_pods() {
    if !wants("the_logs_of_a_workload_follow_its_pods", "plain") {
        return;
    }
    let ns = "kd-it-logs";
    namespace(ns);
    talking(ns, "talk", 2);
    let mut session = Session::start();
    let talk = deployment(ns, "talk");
    session.send(Command::OpenDetail { key: talk.clone() });
    session.send(Command::StartLogs {
        object: talk,
        container: "main".to_string(),
        previous: false,
        follow: true,
    });
    // Each line comes from the Pod it says.
    let mut heard: BTreeMap<String, usize> = BTreeMap::new();
    let mut hear = |session: &mut Session, pods: &[String]| {
        heard.clear();
        let deadline = Instant::now() + LONG;
        while pods
            .iter()
            .any(|pod| heard.get(pod).copied().unwrap_or(0) < 3)
        {
            assert!(Instant::now() < deadline, "{pods:?}: only {heard:?}");
            let event = session.next("a line", LONG, |event| {
                matches!(event, Event::LogLines { .. })
            });
            let Event::LogLines { lines, .. } = event else {
                unreachable!("matched above");
            };
            for line in lines {
                let pod = line.pod.expect("the Pod of the line");
                assert_eq!(line.text, format!("I am {pod}"));
                assert!(line.at.is_some());
                *heard.entry(pod).or_default() += 1;
            }
        }
    };
    let first = pods_of(ns, "talk");
    assert_eq!(first.len(), 2);
    hear(&mut session, &first);

    // One leaves, another comes: its lines come too.
    kubectl(&["-n", ns, "delete", "pod", &first[0], "--wait=false"]);
    let new = until("the new Pod", LONG, || {
        let now = pods_of(ns, "talk");
        now.into_iter().find(|pod| !first.contains(pod))
    });
    hear(&mut session, &[first[1].clone(), new]);
    session.send(Command::StopLogs);
    session.end(&[]);
}

/// The answer of `http://127.0.0.1:<port>/`, `None` while nothing answers.
fn get(port: u16) -> Option<String> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).ok()?;
    let most = Some(Duration::from_secs(5));
    stream.set_read_timeout(most).ok()?;
    let request = "GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n";
    stream.write_all(request.as_bytes()).ok()?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer).ok()?;
    let (head, body) = answer.split_once("\r\n\r\n")?;
    head.contains(" 200 ").then(|| body.trim().to_string())
}

#[test]
fn a_port_forward_comes_back_when_its_pod_is_replaced() {
    let test = "a_port_forward_comes_back_when_its_pod_is_replaced";
    if !wants(test, "plain") {
        return;
    }
    let ns = "kd-it-forward";
    namespace(ns);
    talking(ns, "web", 1);
    apply(&format!(
        "apiVersion: v1\n\
         kind: Service\n\
         metadata: {{name: web, namespace: {ns}}}\n\
         spec: {{selector: {{app: web}}, ports: [{{name: http, port: 80, targetPort: http}}]}}\n"
    ));
    let mut session = Session::start();
    let service = object("", "services", ns, "web");
    session.send(Command::RequestPortForward {
        object: service,
        remote_port: None,
        local_port: None,
    });
    let answer = session.next("the popup", LONG, |event| {
        matches!(
            event,
            Event::PortForwardConfirmation { .. } | Event::PortForwardUnavailable { .. }
        )
    });
    let Event::PortForwardConfirmation { request } = answer else {
        panic!("{answer:?}");
    };
    assert_eq!(request.context, kind_support::CONTEXT);
    assert_eq!(request.ports.len(), 1);
    assert_eq!(request.ports[0].port, 80);
    let local = request.free_local;
    session.send(Command::ConfirmPortForward {
        request: request.request,
        remote_port: 80,
        local_port: local,
    });
    let answer = session.next("the start", LONG, |event| {
        matches!(
            event,
            Event::PortForwardStarted { .. } | Event::PortForwardRejected { .. }
        )
    });
    let Event::PortForwardStarted { id, .. } = answer else {
        panic!("{answer:?}");
    };
    let state = |session: &Session| {
        let forwards = session.host.status().forwards;
        let forward = forwards.into_iter().find(|forward| forward.id == id);
        forward.map(|forward| forward.state)
    };
    // The event comes a moment before the list that holds the row.
    until("the forward", LONG, || match state(&session)? {
        ForwardState::Active => Some(()),
        ForwardState::Failed { stderr, .. } => panic!("{stderr:?}"),
        _ => None,
    });
    let first = pods_of(ns, "web");
    assert_eq!(get(local).as_deref(), Some(&*first[0]));

    // Its Pod is replaced: the same address answers again, by itself.
    kubectl(&["-n", ns, "delete", "pod", &first[0]]);
    // The one that was deleted may answer a moment more, until its node stops it.
    let answers = until("the new Pod to answer", LONG, || {
        get(local).filter(|answers| *answers != first[0])
    });
    assert!(pods_of(ns, "web").contains(&answers), "{answers}");
    until("the row to say so", LONG, || {
        (state(&session) == Some(ForwardState::Active)).then_some(())
    });

    session.send(Command::StopPortForward { id });
    until("the end of the forward", LONG, || {
        (state(&session) == Some(ForwardState::Stopped)).then_some(())
    });
    assert_eq!(get(local), None);
    session.end(&[]);
}
