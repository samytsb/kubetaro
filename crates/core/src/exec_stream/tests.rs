use std::sync::{Arc, Mutex};

use super::fake::{FakeContainer, FakeProgram, FromApp};
use super::*;
use crate::live::fake::{FakeApiServer, FakeResponse, RouteMatch};

const PATH: &str = "/api/v1/namespaces/payments/pods/api-0/exec";

fn request() -> ExecRequest {
    ExecRequest {
        namespace: String::from("payments"),
        pod: String::from("api-0"),
        container: String::from("app"),
        program: String::from("sh"),
    }
}

fn size(cols: u16, rows: u16) -> TerminalSize {
    TerminalSize { cols, rows }
}

fn serving(response: FakeResponse) -> FakeApiServer {
    let server = FakeApiServer::new();
    server.on(RouteMatch::get(PATH), response);
    server
}

/// A session with `program`: what to type in it, what it wrote, how it ends.
struct Session {
    input: mpsc::UnboundedSender<Input>,
    output: Arc<Mutex<Vec<u8>>>,
    end: tokio::task::JoinHandle<Option<ShellEnd>>,
}

impl Session {
    async fn open(program: FakeProgram) -> Session {
        let server = serving(FakeResponse::exec(program));
        let stream = ExecStream::open(&server, &request())
            .await
            .expect("the shell opens");
        let (input, mut typed) = mpsc::unbounded_channel();
        let output = Arc::new(Mutex::new(Vec::new()));
        let written = Arc::clone(&output);
        let end = tokio::spawn(async move {
            stream
                .run(size(100, 30), &mut typed, |bytes| {
                    written.lock().expect("the output").extend_from_slice(bytes);
                })
                .await
        });
        Session { input, output, end }
    }

    fn type_text(&self, text: &str) {
        self.input
            .send(Input::Bytes(text.as_bytes().to_vec()))
            .expect("the session runs");
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.output.lock().expect("the output")).into_owned()
    }

    async fn wait_for(&self, text: &str) {
        for _ in 0..2_000 {
            if self.text().contains(text) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        panic!("{text:?} never came: {:?}", self.text());
    }

    async fn end(self) -> Option<ShellEnd> {
        self.end.await.expect("the session ends")
    }
}

#[tokio::test(start_paused = true)]
async fn a_shell_opens_answers_and_ends_with_the_code_of_its_program() {
    let session = Session::open(FakeProgram::shell()).await;
    session.wait_for("/ # ").await;
    // The first size came with the opening, a new one when the panel changes.
    session.type_text("size\r");
    session.wait_for("100x30").await;
    session
        .input
        .send(Input::Resize(size(140, 40)))
        .expect("the session runs");
    session.type_text("size\r");
    session.wait_for("140x40").await;
    session.type_text("exit\r");
    assert_eq!(session.end().await, Some(ShellEnd::Exited { code: 0 }));
}

#[tokio::test]
async fn the_request_is_the_one_of_the_documentation() {
    let server = serving(FakeResponse::exec(FakeProgram::shell()));
    let odd = ExecRequest {
        program: String::from("/bin/my shell"),
        ..request()
    };
    ExecStream::open(&server, &odd).await.expect("it opens");
    let sent = &server.requests()[0];
    assert_eq!(sent.method, http::Method::GET);
    assert_eq!(
        sent.query.as_deref(),
        Some("container=app&command=%2Fbin%2Fmy%20shell&stdin=true&stdout=true&tty=true")
    );
    assert_eq!(
        sent.headers[header::SEC_WEBSOCKET_PROTOCOL],
        "v5.channel.k8s.io, v4.channel.k8s.io"
    );
    assert!(server.unmatched().is_empty());
}

#[tokio::test]
async fn closing_the_shell_hangs_up_on_the_program() {
    let (told, hung_up) = tokio::sync::oneshot::channel();
    let told = Arc::new(Mutex::new(Some(told)));
    let program = FakeProgram::new(move |mut container: FakeContainer| {
        let told = Arc::clone(&told);
        async move {
            while container.next().await.is_some() {}
            if let Some(told) = told.lock().expect("the sender").take() {
                let _ = told.send(());
            }
        }
    });
    let mut session = Session::open(program).await;
    // The input goes with the tab.
    session.input = mpsc::unbounded_channel().0;
    assert_eq!(session.end().await, None);
    hung_up.await.expect("the program saw the end");
}

#[tokio::test]
async fn a_connection_cut_without_a_word_is_a_lost_connection() {
    let program = FakeProgram::new(|mut container: FakeContainer| async move {
        container.write(b"/ # ").await;
    });
    let session = Session::open(program).await;
    assert_eq!(session.end().await, Some(ShellEnd::ConnectionLost));
}

#[tokio::test(start_paused = true)]
async fn a_server_that_no_longer_answers_is_a_lost_connection() {
    // It read the first messages, then the network went: no byte, no error.
    let program = FakeProgram::new(|mut container: FakeContainer| async move {
        container.write(b"/ # ").await;
        std::future::pending::<()>().await;
        container.write(b"never").await;
    });
    let started = Instant::now();
    let session = Session::open(program).await;
    assert_eq!(session.end().await, Some(ShellEnd::ConnectionLost));
    assert!(started.elapsed() >= SILENCE_LIMIT);
    assert!(started.elapsed() < SILENCE_LIMIT + PING_INTERVAL * 2);
}

#[tokio::test(start_paused = true)]
async fn a_quiet_shell_stays_open() {
    let session = Session::open(FakeProgram::shell()).await;
    session.wait_for("/ # ").await;
    // Lunch. The answers to the pings are enough.
    tokio::time::sleep(Duration::from_secs(3_600)).await;
    session.type_text("size\r");
    session.wait_for("100x30").await;
    drop(session);
}

#[tokio::test]
async fn a_container_that_stops_kills_the_shell() {
    let program = FakeProgram::new(|mut container: FakeContainer| async move {
        container.write(b"/ # ").await;
        container.exit(137).await;
    });
    assert_eq!(
        Session::open(program).await.end().await,
        Some(ShellEnd::Killed)
    );
}

#[tokio::test]
async fn an_image_without_a_shell_says_so() {
    let program = FakeProgram::new(|mut container: FakeContainer| async move {
        let _ = container.next().await;
        container
            .end(
                r#"{"metadata":{},"status":"Failure","reason":"InternalError","code":500,"message":"Internal error occurred: error executing command in container: exec: \"sh\": executable file not found in $PATH: unknown"}"#,
            )
            .await;
    });
    assert_eq!(
        Session::open(program).await.end().await,
        Some(ShellEnd::NoProgram)
    );
    // A runtime that only has the exit code, with nothing typed.
    let program = FakeProgram::new(|mut container: FakeContainer| async move {
        container.exit(127).await;
    });
    assert_eq!(
        Session::open(program).await.end().await,
        Some(ShellEnd::NoProgram)
    );
}

#[tokio::test]
async fn a_program_that_writes_a_lot_loses_nothing() {
    let program = FakeProgram::new(|mut container: FakeContainer| async move {
        for number in 0..400 {
            let line = format!("{number:04}{}\n", "x".repeat(1_000));
            container.write(line.as_bytes()).await;
        }
        container.exit(0).await;
    });
    let session = Session::open(program).await;
    let output = Arc::clone(&session.output);
    assert_eq!(session.end().await, Some(ShellEnd::Exited { code: 0 }));
    let text = String::from_utf8(output.lock().expect("the output").clone()).expect("text");
    let numbers: Vec<usize> = text
        .lines()
        .map(|line| line[..4].parse().expect("a number"))
        .collect();
    assert_eq!(numbers, (0..400).collect::<Vec<_>>());
}

#[tokio::test]
async fn a_large_paste_that_comes_back_as_it_goes_does_not_block() {
    // The echo of a terminal: the pipe holds 64 KB, the paste is 2 MB.
    let program = FakeProgram::new(|mut container: FakeContainer| async move {
        let mut received = 0;
        while let Some(said) = container.next().await {
            if let FromApp::Bytes(bytes) = said {
                received += bytes.len();
                container.write(&bytes).await;
                if received >= 2 * 1024 * 1024 {
                    container.exit(0).await;
                    return;
                }
            }
        }
    });
    let session = Session::open(program).await;
    session.type_text(&"0123456789abcdef".repeat(128 * 1024));
    let output = Arc::clone(&session.output);
    let end = tokio::time::timeout(Duration::from_secs(20), session.end()).await;
    assert_eq!(end.expect("no wait"), Some(ShellEnd::Exited { code: 0 }));
    assert_eq!(output.lock().expect("the output").len(), 2 * 1024 * 1024);
}

#[tokio::test]
async fn a_refusal_of_the_cluster_says_which_one() {
    let refused = |response| async move {
        ExecStream::open(&serving(response), &request())
            .await
            .expect_err("no shell")
    };
    let words = "pods \"api-0\" is forbidden: User \"sam\" cannot get resource \"pods/exec\"";
    assert_eq!(
        refused(FakeResponse::kube_status(403, "Forbidden", words)).await,
        ShellEnd::Forbidden {
            message: words.to_string()
        }
    );
    assert_eq!(
        refused(FakeResponse::kube_status(
            404,
            "NotFound",
            "pods \"api-0\" not found"
        ))
        .await,
        ShellEnd::NotRunning
    );
    // A page of a proxy: nothing of it is shown.
    assert_eq!(
        refused(FakeResponse::status(502).chunk("<html>Bad gateway</html>")).await,
        ShellEnd::Failed {
            status: Some(502),
            message: String::new()
        }
    );
    assert_eq!(
        refused(FakeResponse::fail(TransportError::Unreachable {
            server: String::from("k8s.test"),
            reason: String::from("refused"),
        }))
        .await,
        ShellEnd::Unreachable
    );
}

/// The API server hands on what the kubelet answers as it is: a plain text, not a `Status`.
#[tokio::test]
async fn a_container_that_does_not_run_is_not_a_refusal() {
    let answered = |status: u16, text: &'static str| async move {
        let response = FakeResponse::status(status).chunk(text);
        ExecStream::open(&serving(response), &request())
            .await
            .expect_err("no shell")
    };
    for (status, text) in [
        (500, "container not found (\"other\")"),
        (400, "container not found (\"other\")\n"),
        (500, "container is not running"),
        (
            500,
            "failed to exec in container: container is in CONTAINER_EXITED state",
        ),
    ] {
        assert_eq!(answered(status, text).await, ShellEnd::NotRunning, "{text}");
    }
    // Any other text is said as it is. A page is not, and a gateway speaks of itself.
    for (status, text, said) in [
        (
            500,
            "error dialing backend: No agent available\n",
            "error dialing backend: No agent available",
        ),
        // The socket of the tunnel to the Nodes, not a program of the image.
        (
            500,
            "error dialing backend: dial unix /run/tunnel.sock: connect: no such file or directory",
            "error dialing backend: dial unix /run/tunnel.sock: connect: no such file or directory",
        ),
        (500, "<html>the backend is not running</html>", ""),
        (500, "{\"error\":\"witness\"}", ""),
        (
            502,
            "the backend is not running",
            "the backend is not running",
        ),
    ] {
        let failed = ShellEnd::Failed {
            status: Some(status),
            message: said.to_string(),
        };
        assert_eq!(answered(status, text).await, failed, "{text}");
    }
    // A 401 and a 403 are a refusal, in the words of the kubelet too.
    assert_eq!(
        answered(401, "Unauthorized").await,
        ShellEnd::Refused {
            message: "Unauthorized".to_string()
        }
    );
    let words = "Forbidden (user=kube-apiserver, verb=create, resource=nodes, subresource=proxy)";
    assert_eq!(
        answered(403, words).await,
        ShellEnd::Forbidden {
            message: words.to_string()
        }
    );
}

#[tokio::test(start_paused = true)]
async fn a_server_that_never_answers_does_not_keep_the_tab_waiting() {
    let started = Instant::now();
    let end = ExecStream::open(&serving(FakeResponse::hang()), &request())
        .await
        .expect_err("no shell");
    assert_eq!(end, ShellEnd::Unreachable);
    assert_eq!(started.elapsed(), OPEN_DEADLINE);
}

#[tokio::test]
async fn an_answer_that_is_not_a_websocket_opens_nothing() {
    // 101, without the key of the handshake nor a connection.
    let end = ExecStream::open(
        &serving(FakeResponse::status(101).header("sec-websocket-protocol", "v4.channel.k8s.io")),
        &request(),
    )
    .await
    .expect_err("no shell");
    assert_eq!(
        end,
        ShellEnd::Failed {
            status: None,
            message: String::new()
        }
    );
}

#[test]
fn what_is_typed_never_shows_in_a_debug_output() {
    let typed = Input::Bytes(b"hunter2".to_vec());
    assert_eq!(format!("{typed:?}"), "Bytes(7)");
    let _ = FromApp::Bytes(Vec::new());
}
