//! "Lancer dans un terminal" through the live host, with a recording terminal launcher:
//! no window opens, and neither the real `aws` nor any login CLI runs (the plugin is a
//! fake `aws` script in the temp folder, the only folder of its `PATH`).
//!
//! - A failure with a known login command (`aws sso login --profile dev`) offers it;
//!   on the command the host writes the login script (the `PATH` of plugins and the
//!   login command, mode 0700, no token, no plugin argument or environment value) and
//!   opens the terminal on it; it never retries by itself. Sent while the approval of
//!   that plugin waits, the command opens nothing.
//! - During a session: refused while it is healthy; once a refresh of its credentials
//!   failed because the SSO session expired (a 401 on a LIST), it opens the terminal.
//! - The command is refused (nothing launched, no outcome) while an approval waits,
//!   after a failure whose re-login command is the bare name of an unknown plugin, and
//!   after a failure of the `aws` plugin that offers no login command.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kd_api::connection::{
    ConnectionEvent, ConnectionFailure, ConnectionState, LoginTerminalOutcome,
};
use kd_api::{Code, Command, ConnectionCommand, Event, Kind, ObjectKey};
use kd_core::live::fake::{FakeResponse, RouteMatch};

use super::tests::{Fixture, STEP, plugin_credential, pods_cluster, start_live, wait_live};
use crate::live::LiveHost;
use crate::settings::Platform;
use crate::terminal::{ExecConfig, LaunchCommand, LaunchResult, LauncherHandle, TerminalLauncher};

/// What the fake plugins print: the SSO session expired.
const SSO_EXPIRED: &str =
    "Error when retrieving token from sso: Token has expired and refresh failed";

/// Values the plugin is given: never in the login script.
const WITNESSES: [&str; 3] = [
    "kd-witness-plugin-arg",
    "kd-witness-plugin-env",
    "get-token",
];

/// A launcher that records and says every terminal opened.
#[derive(Default)]
struct Recorder {
    launched: Mutex<Vec<LaunchCommand>>,
}

impl Recorder {
    fn launched(&self) -> Vec<LaunchCommand> {
        self.launched
            .lock()
            .map(|list| list.clone())
            .unwrap_or_default()
    }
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

/// The macOS rules, the scripts in `scripts`, the terminals recorded.
fn recorded_exec(recorder: &Arc<Recorder>, scripts: &Path) -> ExecConfig {
    ExecConfig {
        launcher: LauncherHandle(Arc::clone(recorder) as Arc<dyn TerminalLauncher>),
        script_dir: Some(scripts.to_path_buf()),
        platform: Platform::MacOs,
    }
}

/// Writes the executable `name` into the folder of the fake programs.
fn write_program(fixture: &Fixture, name: &str, body: &str) {
    let program = fixture.bin_dir().join(name);
    std::fs::write(&program, format!("#!/bin/sh\n{body}")).expect("program script");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755))
            .expect("program mode");
    }
}

/// The configuration of the context `aws-dev`, whose exec plugin is the fake `aws`
/// program `plugin` (with a witness argument and environment value), the scripts in
/// `scripts`, the terminals recorded by `recorder`.
fn aws_config(
    fixture: &Fixture,
    plugin: &str,
    recorder: &Arc<Recorder>,
    scripts: &Path,
) -> crate::live::LiveConfig {
    write_program(fixture, "aws", plugin);
    let kubeconfig = fixture.root().join("kubeconfig.yaml");
    std::fs::write(
        &kubeconfig,
        "apiVersion: v1\nkind: Config\ncurrent-context: aws-dev\n\
         clusters:\n  - name: eks\n    cluster:\n      server: https://eks.k8s.test:443\n\
         contexts:\n  - name: aws-dev\n    context:\n      cluster: eks\n      user: aws-user\n\
         users:\n  - name: aws-user\n    user:\n      exec:\n\
         \x20       apiVersion: client.authentication.k8s.io/v1\n\
         \x20       command: aws\n\
         \x20       args: [\"eks\", \"get-token\", \"--witness-arg\", \"kd-witness-plugin-arg\"]\n\
         \x20       env:\n\
         \x20         - name: AWS_PROFILE\n\
         \x20           value: dev\n\
         \x20         - name: KD_PLUGIN_SECRET\n\
         \x20           value: kd-witness-plugin-env\n\
         \x20       interactiveMode: Never\n",
    )
    .expect("kubeconfig");
    std::fs::create_dir_all(scripts).expect("scripts folder");
    let mut config = fixture.config(Some("aws-dev"));
    config.kubeconfig_flags = vec![kubeconfig];
    config.exec = recorded_exec(recorder, scripts);
    config
}

/// Whether a connection change is the outcome of a login in a terminal.
fn is_login_outcome(change: &ConnectionEvent) -> bool {
    matches!(change, ConnectionEvent::LoginInTerminal { .. })
}

/// Reads events until a connection change for which `wanted` holds; keeps every
/// connection change read in `seen`.
fn next_change(
    host: &LiveHost,
    seen: &mut Vec<ConnectionEvent>,
    wanted: impl Fn(&ConnectionEvent) -> bool,
) -> ConnectionEvent {
    let events = host.events();
    let deadline = Instant::now() + STEP;
    while Instant::now() < deadline {
        if let Some(message) = events.recv_timeout(Duration::from_millis(50))
            && let Event::Connection { change } = message.body
        {
            let found = wanted(&change);
            seen.push(change.clone());
            if found {
                return change;
            }
        }
    }
    panic!("timed out after {seen:?}");
}

fn failure_of(change: &ConnectionEvent) -> Option<&ConnectionFailure> {
    match change {
        ConnectionEvent::StateChanged {
            state: ConnectionState::Failed { failure },
        } => Some(failure),
        _ => None,
    }
}

/// Approves the plugin the host asks for.
fn approve(host: &LiveHost) {
    assert!(
        host.wait_for(STEP, |status| status.connection.approval.is_some()),
        "no approval asked: {:?}",
        host.status().connection
    );
    let request = host.connection().approval.expect("approval request");
    host.answer(ConnectionCommand::ApprovePlugin {
        fingerprint: request.fingerprint,
    })
    .expect("answer sent");
}

fn run_login(language: &str) -> ConnectionCommand {
    ConnectionCommand::RunLoginInTerminal {
        language: language.to_string(),
    }
}

#[test]
fn the_login_command_of_an_expired_session_opens_in_a_terminal() {
    let fixture = Fixture::new();
    let runs = fixture.root().join("runs");
    // The `aws` plugin: it counts its runs and says that the SSO session expired.
    let plugin = format!(
        "n=0; [ -f '{runs}' ] && read n < '{runs}'; n=$((n + 1)); echo $n > '{runs}'\n\
         echo '{SSO_EXPIRED}' >&2\n\
         exit 255\n",
        runs = runs.display()
    );
    let scripts = fixture.root().join("scripts");
    let recorder = Arc::new(Recorder::default());
    let config = aws_config(&fixture, &plugin, &recorder, &scripts);
    let server = pods_cluster("dev", &[]);
    let host = start_live(config, &server);
    assert!(
        host.wait_for(STEP, |status| status.connection.approval.is_some()),
        "no approval asked: {:?}",
        host.status().connection
    );
    // While the approval waits: refused, though `aws` has a known login command. The
    // approval wait reads it before the approval (one FIFO channel).
    host.answer(run_login("en")).expect("answer sent");
    approve(&host);

    let mut seen = Vec::new();
    let failed = next_change(&host, &mut seen, |change| failure_of(change).is_some());
    assert!(!seen.iter().any(is_login_outcome), "{seen:?}");
    let failure = failure_of(&failed).expect("a failure");
    assert_eq!(failure.code, Code::AuthCredentialsExpired);
    assert_eq!(
        failure.relogin_command.as_deref(),
        Some("aws sso login --profile dev")
    );
    assert!(
        failure.login_in_terminal,
        "a known login command is offered"
    );

    host.answer(run_login("en")).expect("answer sent");
    let opened = next_change(&host, &mut seen, is_login_outcome);
    assert_eq!(
        opened,
        ConnectionEvent::LoginInTerminal {
            outcome: LoginTerminalOutcome::Launched {
                terminal: "Terminal".to_string()
            }
        }
    );
    let launched = recorder.launched();
    assert_eq!(launched.len(), 1);
    assert_eq!(launched[0].program, PathBuf::from("/usr/bin/open"));
    let script = PathBuf::from(&launched[0].args[2]);
    assert!(script.starts_with(&scripts), "{}", script.display());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&script)
            .map(|metadata| metadata.permissions().mode() & 0o777)
            .unwrap_or_default();
        assert_eq!(mode, 0o700);
    }
    let text = std::fs::read_to_string(&script).expect("the login script");
    assert!(
        text.contains(&format!("export PATH='{}'\n", fixture.bin_dir().display())),
        "{text}"
    );
    assert!(
        text.contains("\n'aws' 'sso' 'login' '--profile' 'dev'\n"),
        "{text}"
    );
    assert!(
        text.contains("Sign in again: aws sso login --profile dev"),
        "{text}"
    );
    assert_eq!(text.matches("export ").count(), 1, "PATH only: {text}");
    for witness in WITNESSES {
        assert!(!text.contains(witness), "{witness} in {text}");
    }
    let _ = std::fs::remove_file(&script);

    // The host does not retry by itself: the plugin ran once and the failure stays.
    std::thread::sleep(Duration::from_millis(200));
    assert!(
        matches!(host.connection().state, ConnectionState::Failed { .. }),
        "{:?}",
        host.connection()
    );
    let ran = std::fs::read_to_string(&runs).unwrap_or_default();
    assert_eq!(ran.trim(), "1", "the plugin ran once");
    // One terminal in all: none for the command sent while the approval waited.
    assert_eq!(recorder.launched().len(), 1);
    host.shutdown().expect("host stops");
}

#[test]
fn a_login_in_a_terminal_outside_such_a_failure_launches_nothing() {
    let fixture = Fixture::new();
    // `kd-fake-plugin` says that its session expired: its re-login command is its bare
    // name, which the host never opens in a terminal.
    fixture.set_plugin(&format!("echo '{SSO_EXPIRED}' >&2\nexit 255\n"));
    let scripts = fixture.root().join("scripts");
    std::fs::create_dir_all(&scripts).expect("scripts folder");
    let recorder = Arc::new(Recorder::default());
    let mut config = fixture.config(None);
    config.exec = recorded_exec(&recorder, &scripts);
    let server = pods_cluster("dev", &[]);
    let host = start_live(config, &server);
    assert!(
        host.wait_for(STEP, |status| status.connection.approval.is_some()),
        "no approval asked: {:?}",
        host.status().connection
    );
    // While the approval waits: refused.
    host.answer(run_login("fr")).expect("answer sent");
    approve(&host);

    let mut seen = Vec::new();
    let failed = next_change(&host, &mut seen, |change| failure_of(change).is_some());
    let failure = failure_of(&failed).expect("a failure");
    assert_eq!(failure.code, Code::AuthCredentialsExpired);
    assert_eq!(failure.relogin_command.as_deref(), Some("kd-fake-plugin"));
    assert!(!failure.login_in_terminal, "no known login command");
    // After a failure without a known login command: refused too.
    host.answer(run_login("fr")).expect("answer sent");
    // "Réessayer" comes after it on the same channel: once the next attempt starts,
    // both commands were read.
    host.answer(ConnectionCommand::Retry).expect("answer sent");
    next_change(&host, &mut seen, |change| {
        *change
            == ConnectionEvent::StateChanged {
                state: ConnectionState::Starting,
            }
    });
    assert!(recorder.launched().is_empty(), "no terminal opened");
    assert!(!seen.iter().any(is_login_outcome), "{seen:?}");
    let left = std::fs::read_dir(&scripts)
        .map(|entries| entries.count())
        .unwrap_or_default();
    assert_eq!(left, 0, "no script written");
    host.shutdown().expect("host stops");
}

#[test]
fn a_failure_of_the_aws_plugin_without_a_login_command_launches_nothing() {
    let fixture = Fixture::new();
    // `aws` fails without saying that its session expired: no login command offered,
    // though the host knows the one of `aws`.
    let plugin = "echo 'unexpected failure' >&2\nexit 1\n";
    let scripts = fixture.root().join("scripts");
    let recorder = Arc::new(Recorder::default());
    let config = aws_config(&fixture, plugin, &recorder, &scripts);
    let server = pods_cluster("dev", &[]);
    let host = start_live(config, &server);
    approve(&host);

    let mut seen = Vec::new();
    let failed = next_change(&host, &mut seen, |change| failure_of(change).is_some());
    let failure = failure_of(&failed).expect("a failure");
    assert_eq!(failure.code, Code::AuthPluginFailed);
    assert_eq!(failure.relogin_command, None);
    assert!(!failure.login_in_terminal);
    host.answer(run_login("en")).expect("answer sent");
    // "Réessayer" comes after it on the same channel: once the next attempt starts,
    // both commands were read.
    host.answer(ConnectionCommand::Retry).expect("answer sent");
    next_change(&host, &mut seen, |change| {
        *change
            == ConnectionEvent::StateChanged {
                state: ConnectionState::Starting,
            }
    });
    assert!(recorder.launched().is_empty(), "no terminal opened");
    assert!(!seen.iter().any(is_login_outcome), "{seen:?}");
    host.shutdown().expect("host stops");
}

#[test]
fn a_session_whose_refresh_found_the_sso_session_expired_opens_the_login_command() {
    let fixture = Fixture::new();
    let runs = fixture.root().join("runs");
    // Run 1 gives a token; every later run says that the SSO session expired.
    let plugin = format!(
        "n=0; [ -f '{runs}' ] && read n < '{runs}'; n=$((n + 1)); echo $n > '{runs}'\n\
         if [ $n -eq 1 ]; then echo '{credential}'; exit 0; fi\n\
         echo '{SSO_EXPIRED}' >&2\n\
         exit 255\n",
        runs = runs.display(),
        credential = plugin_credential(),
    );
    let scripts = fixture.root().join("scripts");
    let recorder = Arc::new(Recorder::default());
    let config = aws_config(&fixture, &plugin, &recorder, &scripts);
    let server = pods_cluster("dev", &[]);
    let host = start_live(config, &server);
    approve(&host);
    wait_live(&host, |_| true);

    // Healthy: refused.
    let mut seen = Vec::new();
    host.answer(run_login("en")).expect("answer sent");
    // Then a LIST of the session gets a 401: the auth layer runs the plugin again, and
    // the SSO session expired. The LIST starts once the namespace of a selected Pod is
    // of interest, which the host learns after the command above (one FIFO channel).
    let secrets = "/api/v1/namespaces/payments/secrets";
    server.on(
        RouteMatch::get(secrets),
        FakeResponse::kube_status(401, "Unauthorized", "Unauthorized"),
    );
    host.commands()
        .send(
            crate::generation_of(&host.pods().load()),
            Command::Select {
                table: kd_api::TableId::Pods,
                key: Some(ObjectKey::namespaced(Kind::Pod, "payments", "api-0")),
            },
        )
        .expect("command sent");
    let failed = next_change(&host, &mut seen, |change| failure_of(change).is_some());
    let failure = failure_of(&failed).expect("a failure");
    assert_eq!(failure.code, Code::AuthCredentialsExpired);
    assert_eq!(
        failure.relogin_command.as_deref(),
        Some("aws sso login --profile dev")
    );
    assert!(failure.login_in_terminal);
    assert!(
        recorder.launched().is_empty(),
        "nothing opened while healthy"
    );
    assert!(!seen.iter().any(is_login_outcome), "{seen:?}");
    assert!(
        !server.requests_to(secrets).is_empty(),
        "the 401 came from the LIST"
    );

    host.answer(run_login("en")).expect("answer sent");
    let opened = next_change(&host, &mut seen, is_login_outcome);
    assert_eq!(
        opened,
        ConnectionEvent::LoginInTerminal {
            outcome: LoginTerminalOutcome::Launched {
                terminal: "Terminal".to_string()
            }
        }
    );
    let launched = recorder.launched();
    assert_eq!(launched.len(), 1);
    let script = PathBuf::from(&launched[0].args[2]);
    let text = std::fs::read_to_string(&script).expect("the login script");
    assert!(
        text.contains("\n'aws' 'sso' 'login' '--profile' 'dev'\n"),
        "{text}"
    );
    let _ = std::fs::remove_file(&script);
    host.shutdown().expect("host stops");
}
