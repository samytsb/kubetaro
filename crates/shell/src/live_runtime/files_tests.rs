//! The files of a container over an in-process fake cluster: the real host, its two threads,
//! the real protocol, and a container that is a script of the test. No kubectl, no socket.
//!
//! - A folder read and a copy to this computer are one request each; nothing is asked before.
//! - A file goes to the container only after the button of its popup, once.
//! - No path, no name and no content is in an event or a log line; the log says one line when
//!   a copy starts and one when it ends.
//! - Leaving the tab, stopping a copy or stopping the host (another context, quit) hangs up on
//!   the program, and nothing half written stays on this computer.

use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kd_api::pod_files::{CopyKind, CopyState, FileCopy, FilesEnd, FolderState, SendProblem};
use kd_api::pod_shell::ShellEnd;
use kd_api::protected::ProtectedAction;
use kd_api::{Command, Event, EventMessage, Kind, ObjectKey};
use kd_core::exec_stream::fake::{FakeContainer, FakeProgram, FromApp};
use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};

use super::protected_tests::{
    CAPTURING, CONTEXT, capture_turn, captured_logs, is_protected_answer, next_matching, send,
};
use super::tests::{Fixture, STEP, dataset_pods, pods_cluster, start_live, wait_live};
use crate::live::LiveHost;
use crate::pod_files::PodFiles;

/// What must be nowhere but on the screen and in the file the user asked for.
const FOLDER: &str = "/run/kd-witness-folder";
const NAME: &str = "kd-witness-name.txt";
const CONTENT: &str = "kd-witness-content";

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
    /// The cluster of one Pod; its execs are answered with `responses`, the last one again
    /// and again.
    fn new(responses: Vec<FakeResponse>) -> Cluster {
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
        let last = responses.len() - 1;
        for (index, response) in responses.into_iter().enumerate() {
            if index == last {
                server.always(RouteMatch::get(&path), response);
            } else {
                server.on(RouteMatch::get(&path), response);
            }
        }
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

    fn files(&self) -> PodFiles {
        self.host.files()
    }

    fn asked(&self) -> usize {
        self.server.requests_to(&self.path).len()
    }

    /// Reads the folder of the test, to its end.
    fn read(&self) -> FolderState {
        let files = self.files();
        files.open(&self.pod, "app", FOLDER);
        until("the folder", || {
            files
                .folder()
                .is_some_and(|view| view.state != FolderState::Reading)
        });
        files.folder().expect("the folder").state
    }

    /// Waits for the end of the copy.
    fn copied(&self) -> FileCopy {
        let files = self.files();
        until("the end of the copy", || {
            files.copy().is_some_and(|copy| !copy.runs())
        });
        files.copy().expect("the copy")
    }

    /// Asks for the popup that sends `source`.
    fn ask_to_send(&mut self, source: &Path) -> (ProtectedAction, Event) {
        let file = self.files().prepare(source).expect("a file to send");
        let action = ProtectedAction::SendFile {
            pod: self.pod.clone(),
            container: "app".to_string(),
            file,
        };
        let command = Command::RequestProtectedAction {
            action: action.clone(),
        };
        send(&self.host, command);
        let answer = next_matching(&self.host, &mut self.seen, is_protected_answer);
        (action, answer)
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

/// A program that writes `text` and ends well.
fn writing(text: &str) -> FakeResponse {
    let text = text.to_string();
    FakeResponse::exec(FakeProgram::new(move |mut container: FakeContainer| {
        let text = text.clone();
        async move {
            container.write(text.as_bytes()).await;
            container.exit(0).await;
        }
    }))
}

/// The list of a folder that holds the file of the test.
fn listing() -> FakeResponse {
    let size = CONTENT.len();
    writing(&format!(
        "S/81a4/{size}/1700000000/0/0/root/root/./{NAME}\n\0E011\0"
    ))
}

/// A program that writes the start of a copy, then waits; `ended` counts the hang-ups.
fn endless(ended: &Arc<Mutex<usize>>) -> FakeResponse {
    let ended = Arc::clone(ended);
    FakeResponse::exec(FakeProgram::new(move |mut container: FakeContainer| {
        let ended = Arc::clone(&ended);
        async move {
            container.write(b"4000000\nstart").await;
            while container.next().await.is_some() {}
            *ended.lock().expect("the count") += 1;
        }
    }))
}

/// A program that takes the content of the test, and keeps it.
fn taking(got: &Arc<Mutex<Vec<u8>>>) -> FakeResponse {
    let got = Arc::clone(got);
    FakeResponse::exec(FakeProgram::new(move |mut container: FakeContainer| {
        let got = Arc::clone(&got);
        async move {
            while got.lock().expect("the bytes").len() < CONTENT.len() {
                match container.next().await {
                    Some(FromApp::Bytes(bytes)) => {
                        got.lock().expect("the bytes").extend_from_slice(&bytes);
                    }
                    Some(FromApp::Resize(_)) => {}
                    None => return,
                }
            }
            container.exit(0).await;
        }
    }))
}

fn names_in(folder: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(folder).expect("the folder");
    entries
        .map(|entry| {
            let name = entry.expect("an entry").file_name();
            name.to_string_lossy().into_owned()
        })
        .collect()
}

#[test]
fn files_come_and_go_and_are_nowhere_else() {
    let _turn = capture_turn();
    let logs = captured_logs();
    let logged_before = logs.lock().map(|buffer| buffer.len()).unwrap_or_default();
    CAPTURING.store(true, Ordering::SeqCst);

    let got = Arc::default();
    let content = format!("{}\n{CONTENT}", CONTENT.len());
    let mut cluster = Cluster::new(vec![listing(), writing(&content), taking(&got), listing()]);
    let files = cluster.files();
    // Nothing is asked of the cluster before the tab is.
    assert_eq!((cluster.asked(), files.folder()), (0, None));
    let FolderState::Read(folder) = cluster.read() else {
        panic!("the folder is read");
    };
    assert_eq!(folder.entries[0].name, NAME);

    let downloads = tempfile::tempdir().expect("a folder");
    files.download(Some(NAME), CopyKind::File, downloads.path().to_path_buf());
    let copy = cluster.copied();
    let there = downloads.path().join(NAME);
    let CopyState::Done(done) = copy.state else {
        panic!("the copy is done: {:?}", copy.state);
    };
    assert_eq!(done.place.as_deref(), Some(&*there));
    assert_eq!(std::fs::read_to_string(&there).expect("it"), CONTENT);
    files.close();
    assert_eq!(files.copy(), None);

    // Back to the container: the popup first.
    let (action, answer) = cluster.ask_to_send(&there);
    let Event::ConfirmationRequired { request } = answer else {
        panic!("a popup: {answer:?}");
    };
    assert_eq!(request.context, CONTEXT);
    assert_eq!(request.action, action);
    let ProtectedAction::SendFile { file, .. } = action else {
        unreachable!("made above");
    };
    let facts = files.prepared(file).expect("what the popup shows");
    assert_eq!(facts.path, format!("{FOLDER}/{NAME}"));
    assert!(facts.replaces);
    assert_eq!(cluster.asked(), 2);
    let confirm = Command::ConfirmProtectedAction {
        request: request.request,
    };
    send(&cluster.host, confirm.clone());
    let sending = next_matching(&cluster.host, &mut cluster.seen, |event| {
        matches!(event, Event::FileSending { .. })
    });
    assert!(matches!(sending, Event::FileSending { pod } if pod == cluster.pod));
    let copy = cluster.copied();
    assert!(matches!(copy.state, CopyState::Done(_)), "{:?}", copy.state);
    assert_eq!(*got.lock().expect("the bytes"), CONTENT.as_bytes());
    // The folder on screen got a file: it is read again.
    until("the folder again", || cluster.asked() == 4);
    // A second press sends nothing.
    send(&cluster.host, confirm);
    next_matching(&cluster.host, &mut cluster.seen, is_protected_answer);
    assert_eq!((cluster.asked(), files.prepared(file)), (4, None));

    let Cluster {
        host, seen, server, ..
    } = cluster;
    let events = host.events();
    let mut said = format!("{seen:?} {:?} {files:?}", host.status());
    said.push_str(&format!("{:?} {:?}", files.folder(), files.copy()));
    while let Some(message) = events.recv_timeout(Duration::from_millis(1)) {
        said.push_str(&format!("{message:?}"));
    }
    host.shutdown().expect("the host stops");
    CAPTURING.store(false, Ordering::SeqCst);
    let logged = logs.lock().map(|buffer| buffer.clone()).unwrap_or_default();
    let logged = String::from_utf8_lossy(&logged[logged_before..]).into_owned();
    let downloads = downloads.path().display().to_string();
    for private in [FOLDER, NAME, CONTENT, &downloads] {
        assert!(!said.contains(private), "in an event: {said}");
        assert!(!logged.contains(private), "in a log line");
    }
    let lines = |text: &str| logged.lines().filter(|line| line.contains(text)).count();
    assert_eq!(lines("file copy started"), 2, "{logged}");
    assert_eq!(lines("file copy ended"), 2, "{logged}");
    assert!(server.unmatched().is_empty());
}

#[test]
fn a_refusal_is_said_where_the_folder_would_be() {
    let _turn = capture_turn();
    let message = "pods \"api-0\" is forbidden: User \"jane\" cannot create resource \"pods/exec\"";
    let refused = FakeResponse::kube_status(403, "Forbidden", message);
    let cluster = Cluster::new(vec![refused, listing()]);
    let forbidden = ShellEnd::Forbidden {
        message: message.to_string(),
    };
    let read = cluster.read();
    assert!(
        read == FolderState::Failed(FilesEnd::Cluster(forbidden)),
        "{read:?}"
    );
    // A file cannot be sent in a folder nobody read.
    let source = tempfile::NamedTempFile::new().expect("a file");
    let problem = cluster.files().prepare(source.path());
    assert_eq!(problem, Err(SendProblem::Moved));
    // Read again, it is there.
    assert!(matches!(cluster.read(), FolderState::Read(_)));
}

#[test]
fn a_file_goes_only_as_its_popup_showed_it() {
    let _turn = capture_turn();
    let got = Arc::default();
    let mut cluster = Cluster::new(vec![listing(), taking(&got)]);
    cluster.read();
    let folder = tempfile::tempdir().expect("a folder");
    let source = |name: &str| {
        let path = folder.path().join(name);
        std::fs::write(&path, CONTENT).expect("a file");
        path
    };
    let files = cluster.files();
    assert_eq!(files.prepare(folder.path()), Err(SendProblem::NotAFile));
    assert_eq!(
        files.prepare(&folder.path().join("gone")),
        Err(SendProblem::NotAFile)
    );
    // Another file was chosen while the first popup was open.
    let (first, answer) = cluster.ask_to_send(&source("first"));
    let Event::ConfirmationRequired { request } = answer else {
        panic!("a popup: {answer:?}");
    };
    let second = files.prepare(&source("second")).expect("a file");
    send(
        &cluster.host,
        Command::ConfirmProtectedAction {
            request: request.request,
        },
    );
    let answer = next_matching(&cluster.host, &mut cluster.seen, is_protected_answer);
    let refused = matches!(&answer, Event::ActionUnavailable { action, .. } if *action == first);
    assert!(refused, "{answer:?}");
    assert!(files.prepared(second).is_some_and(|facts| !facts.replaces));
    assert_eq!((cluster.asked(), files.copy()), (1, None));
    assert!(got.lock().expect("the bytes").is_empty());
}

#[test]
fn a_copy_stops_with_its_button_and_with_the_host() {
    let _turn = capture_turn();
    let ended: Arc<Mutex<usize>> = Arc::default();
    let hung_up = || *ended.lock().expect("the count");
    let mut cluster = Cluster::new(vec![listing(), endless(&ended)]);
    cluster.read();
    let files = cluster.files();
    let downloads = tempfile::tempdir().expect("a folder");
    let start = || {
        files.download(Some(NAME), CopyKind::File, downloads.path().to_path_buf());
        until("the start of the copy", || {
            files.copy().is_some_and(|copy| copy.moved == 5)
        });
    };
    start();
    let copy = files.copy().expect("the copy");
    assert_eq!((copy.total, files.copies()), (Some(4_000_000), true));
    assert_eq!(names_in(downloads.path()), [format!("{NAME}.part")]);
    // One at a time.
    files.download(
        Some("other"),
        CopyKind::File,
        downloads.path().to_path_buf(),
    );
    assert_eq!(files.copy().map(|now| now.id), Some(copy.id));
    // The folder is left: the copy goes on.
    files.forget();
    assert_eq!((files.folder(), files.copies()), (None, true));
    files.stop();
    assert_eq!(
        files.copy().map(|copy| copy.state),
        Some(CopyState::Stopped)
    );
    until("the hang-up", || hung_up() == 1);
    until("the unfinished file to go", || {
        names_in(downloads.path()).is_empty()
    });

    // The app quits: what was written is gone when the call returns.
    files.open(&cluster.pod, "app", FOLDER);
    start();
    files.stop_to_quit();
    assert!(names_in(downloads.path()).is_empty());

    // Another context: the host stops, and the copy with it.
    start();
    cluster.host.stop().expect("the host stops");
    assert!(!files.copies());
    assert!(names_in(downloads.path()).is_empty());
}

#[test]
fn without_a_connection_the_tab_says_so() {
    let _turn = capture_turn();
    let fixture = Fixture::new();
    let server = FakeApiServer::new();
    // The exec plugin of the default context waits for an approval that never comes.
    let host = start_live(fixture.config(None), &server);
    assert!(host.wait_for(STEP, |status| status.connection.approval.is_some()));
    let files = host.files();
    let pod = ObjectKey::namespaced(Kind::Pod, "payments", "api-0");
    files.open(&pod, "app", FOLDER);
    let offline = || Some(FolderState::Failed(FilesEnd::Offline));
    until("the answer", || {
        files.folder().map(|view| view.state) == offline()
    });
    files.download(None, CopyKind::Folder, std::env::temp_dir());
    let failed = CopyState::Failed(FilesEnd::Offline);
    until("the end of the copy", || {
        files.copy().is_some_and(|copy| copy.state == failed)
    });
    assert!(server.requests().is_empty());
}
