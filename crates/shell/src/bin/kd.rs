//! `kd`: the read-only command line around the live host (no UI).
//!
//! ```text
//! kd contexts [--kubeconfig <file>]...          the merged contexts (no network)
//! kd print-env [<marker>]                       what exec plugins get (names and PATH),
//!                                               or the --print-env dump with a marker
//! kd probe --context <ctx> [--seconds <n>]      runs the live watches for n seconds
//!                                               (10 by default) and prints counts per
//!                                               kind, freshness, identity and errors
//! ```
//!
//! `kd probe` only reads: it never runs exec into a container and never reveals a
//! Secret value; it refuses to start without an explicit `--context` (every context is
//! production). Its store is a temporary folder deleted at the end, so no partition is
//! added to the app cache, and the app does not count it as an opening of the context. An
//! exec plugin that was never approved is asked for on the terminal; without a terminal it
//! is not run.
//!
//! `main` is the only place that reads the process environment (`HOME`, `KUBECONFIG`,
//! `SHELL`): everything else receives it as parameters.

use std::ffi::OsString;
use std::io::{BufRead, IsTerminal, Write};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use kd_api::catalog::freshness_key;
use kd_api::connection::{AccessLimitReason, ConnectionState, IdentityStatus};
use kd_api::{ConnectionCommand, ConnectionEvent, Event, Freshness};
use kd_shell::cli::{self, CliArgs};
use kd_shell::contexts::AuthKind;
use kd_shell::live::{LiveConfig, LiveHost, describe_plugin_env, read_contexts};
use kd_shell::{HostStatus, panic};

/// Prints one line on stdout after removing control characters (`display_safe`): the
/// context names, servers, plugin output, URLs and commands come from the kubeconfig or
/// the cluster, and an escape sequence in them must not drive the terminal.
macro_rules! say {
    () => {
        println!()
    };
    ($($arg:tt)*) => {
        println!("{}", kd_api::text::display_safe(&format!($($arg)*)))
    };
}

/// The usage of `kd`.
const USAGE: &str = "\
Usage: kd <command> [options]

Commands:
  contexts                     list the merged kubeconfig contexts (no network)
  print-env [<marker>]         show what exec plugins get (variable names and PATH)
  probe --context <name>       watch the cluster for a few seconds, read only
        [--seconds <n>]        how long to watch (default 10, at most 600)

Options:
  --kubeconfig <file>          kubeconfig file to read (repeatable; default: KUBECONFIG,
                               then ~/.kube/config)
  --context <name>             the context (required by probe)
";

/// The longest `kd probe`.
const MAX_PROBE_SECONDS: u64 = 600;

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let mut stdout = std::io::stdout();
    let mut stderr = std::io::stderr();
    // `--print-env <marker>` (the login-shell reader) is answered before anything else.
    let parsed = match cli::early_startup(args, &mut stdout, &mut stderr) {
        std::ops::ControlFlow::Break(code) => return code,
        std::ops::ControlFlow::Continue(parsed) => parsed,
    };
    let mut rest = parsed
        .ui_args
        .iter()
        .map(|argument| argument.to_string_lossy().into_owned());
    let command = rest.next();
    let rest: Vec<String> = rest.collect();
    match command.as_deref() {
        Some("contexts") if rest.is_empty() => contexts(&parsed),
        Some("print-env") => print_env(&rest),
        Some("probe") => probe(&parsed, &rest),
        Some("help") | Some("--help") | Some("-h") => {
            print!("{USAGE}");
            ExitCode::SUCCESS
        }
        _ => {
            eprint!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

/// The live configuration of the command line (reads `HOME`, `KUBECONFIG` and `SHELL`).
/// `kd` has no log file: what the move of the old app folders did goes to stderr.
fn live_config(parsed: &CliArgs) -> Option<LiveConfig> {
    let (config, error, migration) = LiveConfig::from_process(parsed)?;
    if let Some(line) = migration.line() {
        eprintln!("note: {line}");
    }
    if let Some(error) = error {
        eprintln!(
            "warning: {} is invalid; default settings are used",
            error.path.display()
        );
    }
    Some(config)
}

/// `kd contexts`.
fn contexts(parsed: &CliArgs) -> ExitCode {
    let Some(config) = live_config(parsed) else {
        eprintln!("error: HOME is not set");
        return ExitCode::FAILURE;
    };
    let list = read_contexts(&config);
    if let Some((code, params)) = &list.error {
        eprintln!("error: {code} {params:?}");
        return ExitCode::FAILURE;
    }
    let files: Vec<String> = list
        .files
        .iter()
        .map(|file| file.display().to_string())
        .collect();
    say!("kubeconfig: {}", files.join(", "));
    let rows: Vec<[String; 5]> = list
        .contexts
        .iter()
        .map(|context| {
            [
                format!(
                    "{}{}",
                    // The context asked for, else the kubeconfig's current context.
                    if context.current || (parsed.context.is_none() && context.kubeconfig_current) {
                        "* "
                    } else {
                        "  "
                    },
                    context.name
                ),
                context.server.clone(),
                auth_label(&context.auth),
                context.short_name.clone(),
                context.namespace.clone().unwrap_or_default(),
            ]
        })
        .collect();
    print_table(
        &["  CONTEXT", "SERVER", "AUTH", "SHORT NAME", "NAMESPACE"],
        &rows,
    );
    ExitCode::SUCCESS
}

/// An English label of an auth kind.
fn auth_label(auth: &AuthKind) -> String {
    match auth {
        AuthKind::Exec { plugin } => format!("exec: {plugin}"),
        AuthKind::Token => String::from("token"),
        AuthKind::ClientCertificate => String::from("client certificate"),
        AuthKind::Oidc => String::from("oidc (unsupported)"),
        AuthKind::Anonymous => String::from("anonymous"),
        AuthKind::Unsupported { name } => format!("{name} (unsupported)"),
    }
}

/// Prints aligned columns.
fn print_table<const N: usize>(header: &[&str; N], rows: &[[String; N]]) {
    let mut widths: Vec<usize> = header.iter().map(|title| title.chars().count()).collect();
    for row in rows {
        for (width, cell) in widths.iter_mut().zip(row) {
            *width = (*width).max(cell.chars().count());
        }
    }
    let line = |cells: Vec<&str>| {
        let padded: Vec<String> = cells
            .iter()
            .zip(&widths)
            .map(|(cell, width)| format!("{cell:<width$}"))
            .collect();
        say!("{}", padded.join("  ").trim_end());
    };
    line(header.to_vec());
    for row in rows {
        line(row.iter().map(String::as_str).collect());
    }
}

/// `kd print-env [<marker>]`.
fn print_env(rest: &[String]) -> ExitCode {
    match rest {
        [marker] => {
            let mut stdout = std::io::stdout();
            match cli::print_env(marker, &mut stdout).and_then(|()| stdout.flush()) {
                Ok(()) => ExitCode::SUCCESS,
                Err(_) => ExitCode::FAILURE,
            }
        }
        [] => {
            let Some(config) = live_config(&CliArgs::default()) else {
                eprintln!("error: HOME is not set");
                return ExitCode::FAILURE;
            };
            let summary = describe_plugin_env(&config.env);
            say!("read with: {}", summary.source);
            say!("PATH:");
            for entry in &summary.path {
                say!("  {entry}");
            }
            say!("variables ({}, values not shown):", summary.names.len());
            for name in &summary.names {
                say!("  {name}");
            }
            ExitCode::SUCCESS
        }
        _ => {
            eprint!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

/// `kd probe --context <ctx> [--seconds <n>]`.
fn probe(parsed: &CliArgs, rest: &[String]) -> ExitCode {
    let Some(context) = parsed.context.clone() else {
        eprintln!(
            "error: kd probe needs an explicit --context <name> (every context is treated as production)"
        );
        return ExitCode::from(2);
    };
    let seconds = match probe_seconds(rest) {
        Ok(seconds) => seconds,
        Err(message) => {
            eprintln!("error: {message}");
            return ExitCode::from(2);
        }
    };
    let Some(mut config) = live_config(parsed) else {
        eprintln!("error: HOME is not set");
        return ExitCode::FAILURE;
    };
    panic::install_panic_hook(config.dirs.logs.clone());
    // A throwaway store: the probe adds no partition to the app cache. Nor is it an opening
    // of the context in the app.
    let cache = std::env::temp_dir().join(format!("kd-probe-{}", std::process::id()));
    config.dirs.cache = cache.clone();
    config.keep_last_opened = false;
    let host = match LiveHost::start(config) {
        Ok(host) => host,
        Err(error) => {
            eprintln!("error: {error}");
            return ExitCode::FAILURE;
        }
    };
    if !host.contexts().iter().any(|entry| entry.name == context) {
        eprintln!("error: context {context} is not in the kubeconfig");
        let _ = host.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
        return ExitCode::FAILURE;
    }
    say!("probing {context} for {seconds} s (read only)");
    let deadline = Instant::now() + Duration::from_secs(seconds);
    let events = host.events();
    while Instant::now() < deadline {
        let Some(message) = events.recv_timeout(Duration::from_millis(200)) else {
            continue;
        };
        if let Event::Connection { change } = message.body {
            report_change(&host, change);
        }
    }
    let status = host.status();
    let _ = host.shutdown();
    let _ = std::fs::remove_dir_all(&cache);
    print_report(&status);
    if *status.connection.shown_state() == ConnectionState::Connected {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// The `--seconds` value.
fn probe_seconds(rest: &[String]) -> Result<u64, String> {
    match rest {
        [] => Ok(10),
        [flag, value] if flag == "--seconds" => match value.parse::<u64>() {
            Ok(seconds) if (1..=MAX_PROBE_SECONDS).contains(&seconds) => Ok(seconds),
            _ => Err(format!("--seconds takes 1 to {MAX_PROBE_SECONDS}")),
        },
        _ => Err(String::from("kd probe takes only --context and --seconds")),
    }
}

/// Prints one connection change while probing, and answers an approval request.
fn report_change(host: &LiveHost, change: ConnectionEvent) {
    match change {
        ConnectionEvent::StateChanged { state } => match state {
            ConnectionState::Interactive {
                plugin,
                url,
                device_code,
                ..
            } => {
                say!("{plugin} waits for a login in the browser");
                if let Some(url) = url {
                    say!("  open {url}");
                }
                if let Some(code) = device_code {
                    say!("  code {code}");
                }
            }
            ConnectionState::Failed { failure } => {
                say!("connection failed: {}", failure.code);
                if let Some(command) = &failure.relogin_command {
                    say!("  run again in a terminal: {command}");
                }
                if let Some(hint) = &failure.install_hint {
                    say!("  install hint: {hint}");
                }
            }
            other => say!("connection: {}", state_label(&other)),
        },
        ConnectionEvent::ApprovalRequested { request } => {
            say!(
                "exec plugin {} is not approved yet\n  program: {}\n  kubeconfig: {}",
                request.plugin,
                request.program,
                request.kubeconfig_file
            );
            let approved = std::io::stdin().is_terminal() && ask("Run it now and remember? [y/N] ");
            let answer = if approved {
                ConnectionCommand::ApprovePlugin {
                    fingerprint: request.fingerprint,
                }
            } else {
                say!("  not run (approve it in the app, or run kd probe in a terminal)");
                ConnectionCommand::RejectPlugin {
                    fingerprint: request.fingerprint,
                }
            };
            let _ = host.answer(answer);
        }
        ConnectionEvent::IdentityChecked { identity } => {
            say!("identity: {}", identity_label(&identity));
        }
        ConnectionEvent::AccessLimited { limit } => {
            say!("{}: {}", limit.kind.as_str(), limit_label(&limit.reason));
        }
        // kd probe never asks for a terminal.
        ConnectionEvent::LoginInTerminal { .. } => {}
    }
}

/// Asks a yes/no question on the terminal.
fn ask(question: &str) -> bool {
    print!("{question}");
    let _ = std::io::stdout().flush();
    let mut answer = String::new();
    if std::io::stdin().lock().read_line(&mut answer).is_err() {
        return false;
    }
    matches!(answer.trim(), "y" | "Y" | "yes")
}

/// An English label of a connection state.
fn state_label(state: &ConnectionState) -> String {
    match state {
        ConnectionState::Offline => String::from("offline"),
        ConnectionState::Starting => String::from("reading the kubeconfig and the environment"),
        ConnectionState::AwaitingApproval { plugin } => format!("waiting for approval of {plugin}"),
        ConnectionState::Connecting {
            plugin: Some(plugin),
            ..
        } => {
            format!("connecting ({plugin})")
        }
        ConnectionState::Connecting { plugin: None, .. } => String::from("connecting"),
        ConnectionState::Interactive { plugin, .. } => {
            format!("waiting for {plugin} in the browser")
        }
        ConnectionState::Connected => String::from("connected"),
        ConnectionState::Failed { failure } => format!("failed ({})", failure.code),
    }
}

/// An English label of an identity status.
fn identity_label(identity: &IdentityStatus) -> String {
    match identity {
        IdentityStatus::Unconfirmed => String::from("not confirmed"),
        IdentityStatus::Unavailable => String::from("not confirmed (SelfSubjectReview not served)"),
        IdentityStatus::Confirmed { user, groups } => {
            format!("confirmed: {user} (groups: {})", groups.join(", "))
        }
        IdentityStatus::Different { user, .. } => {
            format!("confirmed: {user}; the cache of another identity was hidden")
        }
    }
}

/// An English label of an access limit.
fn limit_label(reason: &AccessLimitReason) -> String {
    match reason {
        AccessLimitReason::Rights {
            namespaces, can_i, ..
        } => format!(
            "cluster-wide list refused, watched in {} namespaces{}",
            namespaces.len(),
            can_i
                .as_deref()
                .map(|command| format!(" (check: {command})"))
                .unwrap_or_default()
        ),
        AccessLimitReason::Unreadable { can_i, .. } => format!(
            "not readable{}",
            can_i
                .as_deref()
                .map(|command| format!(" (check: {command})"))
                .unwrap_or_default()
        ),
        AccessLimitReason::NamespaceCap { tracked, total, .. } => {
            format!("{tracked} namespaces of {total} (cap)")
        }
    }
}

/// An English label of a freshness.
fn freshness_label(freshness: &Freshness) -> String {
    freshness_key(freshness)
        .trim_start_matches("freshness.")
        .replace('_', " ")
}

/// Prints the final report of `kd probe`.
fn print_report(status: &HostStatus) {
    let connection = &status.connection;
    say!();
    say!(
        "context     {}",
        connection.context.as_deref().unwrap_or("-")
    );
    say!("connection  {}", state_label(connection.shown_state()));
    say!("identity    {}", identity_label(&connection.identity));
    say!(
        "server      {}",
        connection.server_version.as_deref().unwrap_or("unknown")
    );
    if connection.tls_verification_disabled {
        say!("tls         NOT VERIFIED (insecure-skip-tls-verify)");
    }
    say!();
    let rows: Vec<[String; 4]> = status
        .objects
        .iter()
        .map(|count| {
            let scopes: Vec<String> = status
                .scopes
                .iter()
                .filter(|scope| scope.kind == count.kind)
                .map(|scope| {
                    let label = freshness_label(&scope.freshness);
                    match &scope.namespace {
                        Some(namespace) => format!("{namespace}: {label}"),
                        None => label,
                    }
                })
                .collect();
            [
                count.kind.as_str().to_string(),
                count.objects.to_string(),
                count.undecoded.to_string(),
                if scopes.is_empty() {
                    String::from("not watched")
                } else {
                    scopes.join(", ")
                },
            ]
        })
        .collect();
    print_table(&["KIND", "OBJECTS", "UNDECODED", "FRESHNESS"], &rows);
    for limit in &connection.limits {
        say!("{}: {}", limit.kind.as_str(), limit_label(&limit.reason));
    }
    if !status.errors.is_empty() {
        say!();
        say!("errors (last {}):", status.errors.len());
        for error in &status.errors {
            let scope = match (&error.kind, &error.namespace) {
                (Some(kind), Some(namespace)) => format!("{} in {namespace}", kind.as_str()),
                (Some(kind), None) => kind.as_str().to_string(),
                (None, _) => String::from("connection"),
            };
            say!("  {}  {scope}", error.code);
        }
    }
}
