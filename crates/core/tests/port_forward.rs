//! A port-forward with a fake kubectl (`/bin/sh` scripts in a temp folder): what its
//! output turns into, and the whole process group killed on stop, on drop and at quit.
//! No real kubectl runs and no cluster is contacted.

mod auth_support;

use std::sync::Mutex;
use std::time::Duration;

use auth_support::{FakeDir, file_complete, process_alive, wait_until};
use kd_api::Code;
use kd_api::codes::param;
use kd_api::port_forward::ForwardKind;
use kd_core::live::ResolvedEnv;
use kd_core::port_forward::{
    CancellationToken, ForwardCommand, ForwardEnd, ForwardTarget, kill_all, parse_forwarding,
    run_forward,
};

/// `kill_all` is process-wide: the tests of this file run one at a time.
static TURN: Mutex<()> = Mutex::new(());

/// The local port of the fakes (nothing listens on it: the scripts only print).
const LOCAL: u16 = 18_080;

/// The command of the fake `kubectl` script `body`, with a system PATH only.
fn fake(dir: &FakeDir, body: &str) -> ForwardCommand {
    let program = dir.script("kubectl", body);
    let env = ResolvedEnv::from_pairs([("PATH".to_string(), "/usr/bin:/bin".to_string())]);
    ForwardCommand::new(program, Vec::new(), &env, None, None)
}

/// The Service the fakes forward to.
fn target() -> ForwardTarget {
    ForwardTarget {
        context: "dev".to_string(),
        namespace: "payments".to_string(),
        kind: ForwardKind::Service,
        name: "api".to_string(),
        local: LOCAL,
        remote: 80,
    }
}

/// The Forwarding line of the fakes.
fn forwarding_line() -> String {
    format!("echo 'Forwarding from 127.0.0.1:{LOCAL} -> 80'")
}

/// The code, params and stderr of a failed end.
fn failure(end: &ForwardEnd) -> (Code, kd_api::Params, Option<i32>, Vec<String>) {
    match end {
        ForwardEnd::Failed {
            code,
            params,
            exit_code,
            stderr,
            ..
        } => (*code, params.clone(), *exit_code, stderr.clone()),
        ForwardEnd::Stopped => panic!("stopped, not failed"),
    }
}

/// The pid written on the first line of `path`.
fn pid_in(path: &std::path::Path) -> u32 {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| text.trim().parse().ok())
        .unwrap_or_else(|| panic!("no pid in {}", path.display()))
}

/// A runtime for one test (the lock of [`TURN`] is held outside of it).
fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("test runtime")
}

#[test]
fn kubectl_output_becomes_states() {
    let _turn = TURN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    runtime().block_on(output_states());
}

#[test]
fn stop_and_drop_kill_the_whole_group() {
    let _turn = TURN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    runtime().block_on(stop_drop_and_quit());
}

async fn output_states() {
    // The pure table.
    assert!(parse_forwarding(
        "Forwarding from 127.0.0.1:8080 -> 80",
        8080
    ));
    assert!(parse_forwarding(
        "Forwarding from 127.0.0.1:8080 -> 8443",
        8080
    ));
    assert!(!parse_forwarding("Forwarding from [::1]:8080 -> 80", 8080));
    assert!(!parse_forwarding(
        "Forwarding from 127.0.0.1:8080 -> 80",
        8081
    ));
    assert!(!parse_forwarding("Handling connection for 8080", 8080));

    // (a) Active, then a lost connection; the witness token never stays.
    let dir = FakeDir::new();
    let command = fake(
        &dir,
        &format!(
            "{}\nsleep 0.2\necho 'Authorization: Bearer witness-bearer-0123' >&2\n\
             echo 'error: lost connection to pod' >&2\nexec sleep 300",
            forwarding_line()
        ),
    );
    let actives = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = std::sync::Arc::clone(&actives);
    let end = run_forward(
        command,
        target(),
        Duration::from_secs(10),
        move || {
            counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        },
        CancellationToken::new(),
    )
    .await;
    let (code, _, _, stderr) = failure(&end);
    assert_eq!(code, Code::PortForwardLostConnection);
    assert_eq!(actives.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert!(
        stderr.iter().any(|line| line.contains("lost connection")),
        "{stderr:?}"
    );
    assert!(!format!("{end:?}").contains("witness"), "{end:?}");

    // (a2) kubectl goes on after its Pod died and says so on a connection of the user:
    // the run ends, and the whole group with it.
    let dir = FakeDir::new();
    let pid_file = dir.path("pid");
    let command = fake(
        &dir,
        &format!(
            "echo $$ > '{}'\n{}\necho 'Handling connection for {LOCAL}'\n\
             echo 'E1224 10:00:00.000000 1 portforward.go:413] \"Unhandled Error\" err=\"an error \
             occurred forwarding {LOCAL} -> 80: error forwarding port 80 to pod 3a9f, uid : \
             failed to find sandbox in store: not found\"' >&2\nexec sleep 300",
            pid_file.display(),
            forwarding_line()
        ),
    );
    let end = run_forward(
        command,
        target(),
        Duration::from_secs(10),
        || {},
        CancellationToken::new(),
    )
    .await;
    assert_eq!(failure(&end).0, Code::PortForwardPodGone);
    let leader = pid_in(&pid_file);
    assert!(
        wait_until(Duration::from_secs(5), || !process_alive(leader)).await,
        "kubectl {leader} outlived its Pod"
    );

    // (b) The local port is taken: kubectl says so and exits 1.
    let dir = FakeDir::new();
    let command = fake(
        &dir,
        &format!(
            "echo 'Unable to listen on port {LOCAL}: Listeners failed to create with the following errors: \
             [unable to create listener: Error listen tcp4 127.0.0.1:{LOCAL}: bind: address already in use]' >&2\n\
             exit 1"
        ),
    );
    let end = run_forward(
        command,
        target(),
        Duration::from_secs(10),
        || {},
        CancellationToken::new(),
    )
    .await;
    let (code, params, exit_code, _) = failure(&end);
    assert_eq!(code, Code::PortForwardLocalPortBusy);
    assert_eq!(params.get(param::PORT).map(String::as_str), Some("18080"));
    assert_eq!(exit_code, Some(1));

    // (c) A silent exit, leaving a grandchild behind: its group is killed too.
    let dir = FakeDir::new();
    let child_file = dir.path("grandchild");
    let command = fake(
        &dir,
        &format!("sleep 300 &\necho $! > '{}'\nexit 3", child_file.display()),
    );
    let end = run_forward(
        command,
        target(),
        Duration::from_secs(10),
        || {},
        CancellationToken::new(),
    )
    .await;
    let (code, params, exit_code, _) = failure(&end);
    assert_eq!(code, Code::PortForwardExited);
    assert_eq!(params.get(param::EXIT_CODE).map(String::as_str), Some("3"));
    assert_eq!(exit_code, Some(3));
    let grandchild = pid_in(&child_file);
    assert!(
        wait_until(Duration::from_secs(5), || !process_alive(grandchild)).await,
        "the grandchild {grandchild} of an exited kubectl still runs"
    );

    // (d) Nothing printed: the start timeout, and the group is gone.
    let dir = FakeDir::new();
    let pid_file = dir.path("pid");
    let command = fake(
        &dir,
        &format!("echo $$ > '{}'\nexec sleep 300", pid_file.display()),
    );
    let end = run_forward(
        command,
        target(),
        Duration::from_millis(300),
        || {},
        CancellationToken::new(),
    )
    .await;
    let (code, params, _, _) = failure(&end);
    assert_eq!(code, Code::PortForwardStartTimeout);
    assert_eq!(params.get(param::SECONDS).map(String::as_str), Some("1"));
    let leader = pid_in(&pid_file);
    assert!(
        wait_until(Duration::from_secs(5), || !process_alive(leader)).await,
        "the leader {leader} still runs"
    );
}

/// A fake that starts a grandchild, writes both pids, prints the Forwarding line and
/// sleeps; returns its command and the two pid files (grandchild, leader).
fn sleeper(dir: &FakeDir) -> (ForwardCommand, std::path::PathBuf, std::path::PathBuf) {
    let child_file = dir.path("grandchild");
    let leader_file = dir.path("leader");
    let command = fake(
        dir,
        &format!(
            "sleep 300 &\necho $! > '{}'\necho $$ > '{}'\n{}\nexec sleep 300",
            child_file.display(),
            leader_file.display(),
            forwarding_line()
        ),
    );
    (command, child_file, leader_file)
}

/// Waits until both pid files are written; returns (grandchild, leader).
async fn pids(child_file: &std::path::Path, leader_file: &std::path::Path) -> (u32, u32) {
    assert!(
        wait_until(Duration::from_secs(10), || file_complete(child_file)
            && file_complete(leader_file))
        .await,
        "the fake did not start"
    );
    (pid_in(child_file), pid_in(leader_file))
}

/// Whether both processes are gone within 5 s.
async fn both_gone(grandchild: u32, leader: u32) -> bool {
    wait_until(Duration::from_secs(5), || {
        !process_alive(grandchild) && !process_alive(leader)
    })
    .await
}

async fn stop_drop_and_quit() {
    // Stop.
    let dir = FakeDir::new();
    let (command, child_file, leader_file) = sleeper(&dir);
    let stop = CancellationToken::new();
    let task = tokio::spawn(run_forward(
        command,
        target(),
        Duration::from_secs(30),
        || {},
        stop.clone(),
    ));
    let (grandchild, leader) = pids(&child_file, &leader_file).await;
    stop.cancel();
    let end = task.await.expect("the forward task ends");
    assert_eq!(end, ForwardEnd::Stopped);
    assert!(both_gone(grandchild, leader).await, "stop left the group");

    // The future dropped (the host went away).
    let dir = FakeDir::new();
    let (command, child_file, leader_file) = sleeper(&dir);
    let task = tokio::spawn(run_forward(
        command,
        target(),
        Duration::from_secs(30),
        || {},
        CancellationToken::new(),
    ));
    let (grandchild, leader) = pids(&child_file, &leader_file).await;
    task.abort();
    let _ = task.await;
    assert!(both_gone(grandchild, leader).await, "a drop left the group");

    // Quit.
    let dir = FakeDir::new();
    let (command, child_file, leader_file) = sleeper(&dir);
    let task = tokio::spawn(run_forward(
        command,
        target(),
        Duration::from_secs(30),
        || {},
        CancellationToken::new(),
    ));
    let (grandchild, leader) = pids(&child_file, &leader_file).await;
    assert!(kill_all() >= 1);
    assert!(
        both_gone(grandchild, leader).await,
        "kill_all left the group"
    );
    let end = task.await.expect("the forward task ends");
    assert_eq!(end, ForwardEnd::Stopped, "a quit is no failure to retry");
}
