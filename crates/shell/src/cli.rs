//! Command line of the app.
//!
//! Hand-written parser, no new dependency, shared by the UI (`kd-dioxus`) and the `kd`
//! binary.
//!
//! # Flags
//!
//! | Flag | Field | Notes |
//! |---|---|---|
//! | `--kubeconfig <file>` | [`CliArgs::kubeconfig`] | repeatable, in order |
//! | `--context <name>` | [`CliArgs::context`] | the last one wins |
//! | `--log-level <level>` | [`CliArgs::log_level`] | `error`, `warn`, `info` (default), `debug`, `trace`; no raw `RUST_LOG` |
//! | `--restart-count <n>` | [`CliArgs::restart_count`] | set by the shell when it relaunches the process after a core panic |
//! | `--restart-at <unix-ms>` | [`CliArgs::restart_times`] | repeatable; the times of the recent restarts, set with `--restart-count` |
//! | `--added-kubeconfig <file>` | [`CliArgs::added_kubeconfigs`] | repeatable, in order; set by the shell when it relaunches: every kubeconfig file opened in the app ("Open a kubeconfig file…", the remembered ones included) |
//! | `--print-env <marker>` | [`Startup::PrintEnv`] | see below |
//!
//! Every flag takes a value, also in the `--flag=value` form. A value that starts with
//! `--` is taken as a missing value (`--context --log-level` is an error, not a context
//! named `--log-level`).
//!
//! Flags the shell does not know are kept, in order, in [`CliArgs::ui_args`] for the UI
//! (`--window`, `--lang`, `--open-picker`...). After `--`, the shell parses nothing: `--`
//! and everything after it go to [`CliArgs::ui_args`].
//!
//! # `--print-env`
//!
//! `--print-env <marker>` wins over every other flag: [`parse`] returns
//! [`Startup::PrintEnv`] and `main` calls [`print_env`] then exits 0, before any UI
//! and without taking the instance lock. The login shell runs the app this way to dump its
//! environment.
//!
//! Every binary of the app (`kd-dioxus`, `kd`) must call [`early_startup`]
//! first in `main`, before logging, the lock or any window:
//!
//! ```no_run
//! use std::ops::ControlFlow;
//! use std::process::ExitCode;
//!
//! fn main() -> ExitCode {
//!     let args = match kd_shell::cli::early_startup(
//!         std::env::args_os().skip(1),
//!         &mut std::io::stdout(),
//!         &mut std::io::stderr(),
//!     ) {
//!         ControlFlow::Break(code) => return code,
//!         ControlFlow::Continue(args) => args,
//!     };
//!     // ... logging, lock, UI with `args` ...
//!     # let _ = args;
//!     ExitCode::SUCCESS
//! }
//! ```
//!
//! Otherwise the login shell, which runs the app with `--print-env`, would start a
//! full instance instead of a dump. [`crate::login_env::checked_env_source`] refuses
//! the login shell in a process that did not call [`early_startup`].

use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};

use kd_api::UnixMillis;
use thiserror::Error;

use crate::logging::LogLevel;
use crate::panic::RestartDecision;

/// `--kubeconfig`.
pub const KUBECONFIG_FLAG: &str = "--kubeconfig";
/// `--context`.
pub const CONTEXT_FLAG: &str = "--context";
/// `--log-level`.
pub const LOG_LEVEL_FLAG: &str = "--log-level";
/// `--restart-count`.
pub const RESTART_COUNT_FLAG: &str = "--restart-count";
/// `--restart-at`.
pub const RESTART_AT_FLAG: &str = "--restart-at";
/// `--added-kubeconfig`.
pub const ADDED_KUBECONFIG_FLAG: &str = "--added-kubeconfig";
/// `--print-env`.
pub const PRINT_ENV_FLAG: &str = "--print-env";

/// The usage text of the shell flags, printed on stderr with a [`CliError`].
pub const USAGE: &str = "\
Usage: Kubetaro [options] [ui options]

Options:
  --kubeconfig <file>     kubeconfig file to read (repeatable; default: KUBECONFIG, then ~/.kube/config)
  --context <name>        context to open
  --log-level <level>     error, warn, info (default), debug or trace
  --restart-count <n>     set by the app itself when it restarts after a crash
  --restart-at <unix-ms>  set by the app itself when it restarts after a crash (repeatable)
  --added-kubeconfig <file>
                          set by the app itself when it restarts after a crash (repeatable)
";

/// The parsed command line.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CliArgs {
    /// `--kubeconfig` files, in order.
    pub kubeconfig: Vec<PathBuf>,
    /// `--context`.
    pub context: Option<String>,
    /// `--log-level`, `info` by default.
    pub log_level: LogLevel,
    /// `--restart-count`: how many restarts led to this process, 0 on a normal start.
    pub restart_count: u32,
    /// `--restart-at` times, in order: when the recent restarts happened (Unix
    /// milliseconds). The last one is the panic that started this process.
    pub restart_times: Vec<UnixMillis>,
    /// `--added-kubeconfig` files, in order: every kubeconfig file the previous process
    /// had opened in the app ("Open a kubeconfig file…", the ones remembered in
    /// `preferences.toml` included: a write that failed cannot lose one), read after the
    /// others ([`crate::live::LiveConfig::added_kubeconfigs`]), so that a relaunch after
    /// a core panic finds a context that only one of them holds. The relaunched process
    /// lists each file once, with the remembered ones.
    pub added_kubeconfigs: Vec<PathBuf>,
    /// Arguments the shell does not know, for the UI.
    pub ui_args: Vec<OsString>,
}

impl CliArgs {
    /// The arguments to relaunch the process with after a core panic at `panic_at`: the
    /// same flags, the restart chain updated, then the UI arguments.
    ///
    /// The chain keeps the restart times still inside the restart window at
    /// `panic_at` and adds `panic_at`; `--restart-count` becomes the number of restarts
    /// that still count (the kept times, the new one, and any earlier restart whose time
    /// is unknown). The relaunched process then gets the same decision as
    /// [`CliArgs::next_restart`] gave here, through [`CliArgs::restart_decision`].
    pub fn relaunch_args(&self, panic_at: UnixMillis) -> Vec<OsString> {
        let mut args: Vec<OsString> = Vec::new();
        for file in &self.kubeconfig {
            args.push(KUBECONFIG_FLAG.into());
            args.push(file.clone().into_os_string());
        }
        if let Some(context) = &self.context {
            args.push(format!("{CONTEXT_FLAG}={context}").into());
        }
        for file in &self.added_kubeconfigs {
            args.push(ADDED_KUBECONFIG_FLAG.into());
            args.push(file.clone().into_os_string());
        }
        args.push(format!("{LOG_LEVEL_FLAG}={}", self.log_level).into());
        let kept: Vec<UnixMillis> = self
            .restart_times
            .iter()
            .copied()
            .filter(|at| crate::panic::is_recent(*at, panic_at))
            .collect();
        let next = self
            .unknown_restarts()
            .saturating_add(u32::try_from(kept.len()).unwrap_or(u32::MAX))
            .saturating_add(1);
        args.push(format!("{RESTART_COUNT_FLAG}={next}").into());
        for at in kept.iter().chain(std::iter::once(&panic_at)) {
            args.push(format!("{RESTART_AT_FLAG}={at}").into());
        }
        args.extend(self.ui_args.iter().cloned());
        args
    }

    /// The decision for a panic of this process at `now`
    /// ([`crate::panic::next_restart`] over the restart chain of this process).
    pub fn next_restart(&self, now: UnixMillis) -> RestartDecision {
        crate::panic::next_restart(self.restart_count, &self.restart_times, now)
    }

    /// The decision that started this process: `None` on a normal start
    /// (`--restart-count` 0), else the decision the panicking process made, computed
    /// again from the chain it passed on (the last `--restart-at` is that panic).
    pub fn restart_decision(&self) -> Option<RestartDecision> {
        let earlier_count = self.restart_count.checked_sub(1)?;
        let decision = match self.restart_times.split_last() {
            Some((panic_at, earlier)) => {
                crate::panic::next_restart(earlier_count, earlier, *panic_at)
            }
            // No time at all: every earlier restart counts, the time does not matter.
            None => crate::panic::next_restart(earlier_count, &[], 0),
        };
        Some(decision)
    }

    /// The restarts counted by `--restart-count` that have no `--restart-at` time.
    fn unknown_restarts(&self) -> u32 {
        let known = u32::try_from(self.restart_times.len()).unwrap_or(u32::MAX);
        self.restart_count.saturating_sub(known)
    }
}

/// What `main` does after parsing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Startup {
    /// `--print-env <marker>`: write the environment dump and exit (no UI, no lock).
    PrintEnv {
        /// The marker given by the reader.
        marker: String,
    },
    /// Start the app.
    Run(CliArgs),
}

/// A command line that cannot be parsed. Printed on stderr with the usage before any
/// UI (exit code 2), so it carries no catalog code.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CliError {
    /// A flag needs a value.
    #[error("{flag} needs a value")]
    MissingValue {
        /// The flag.
        flag: String,
    },
    /// A value is invalid.
    #[error("invalid value for {flag}")]
    InvalidValue {
        /// The flag.
        flag: String,
    },
}

/// Parses `args` (without the program name).
pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Startup, CliError> {
    let args: Vec<OsString> = args.into_iter().collect();
    if let Some(marker) = find_print_env(&args)? {
        return Ok(Startup::PrintEnv { marker });
    }

    let mut parsed = CliArgs::default();
    let mut rest = args.into_iter();
    while let Some(argument) = rest.next() {
        let Some(text) = argument.to_str() else {
            // Not UTF-8: not one of our flags.
            parsed.ui_args.push(argument);
            continue;
        };
        if text == "--" {
            parsed.ui_args.push(argument);
            parsed.ui_args.extend(rest.by_ref());
            break;
        }
        let (flag, inline_value) = split_flag(text);
        match flag {
            KUBECONFIG_FLAG => {
                let value = take_value(flag, inline_value, &mut rest)?;
                if value.is_empty() {
                    return Err(invalid(flag));
                }
                parsed.kubeconfig.push(PathBuf::from(value));
            }
            ADDED_KUBECONFIG_FLAG => {
                let value = take_value(flag, inline_value, &mut rest)?;
                if value.is_empty() {
                    return Err(invalid(flag));
                }
                parsed.added_kubeconfigs.push(PathBuf::from(value));
            }
            CONTEXT_FLAG => {
                let value = take_text(flag, inline_value, &mut rest)?;
                // A blank name is no name: the kubeconfig would resolve it to its
                // current-context, past the launch rule (first launch, listed and
                // supported): refused.
                if value.trim().is_empty() {
                    return Err(invalid(flag));
                }
                parsed.context = Some(value);
            }
            LOG_LEVEL_FLAG => {
                let value = take_text(flag, inline_value, &mut rest)?;
                parsed.log_level = value.parse().map_err(|_| invalid(flag))?;
            }
            RESTART_COUNT_FLAG => {
                let value = take_text(flag, inline_value, &mut rest)?;
                parsed.restart_count = value.parse().map_err(|_| invalid(flag))?;
            }
            RESTART_AT_FLAG => {
                let value = take_text(flag, inline_value, &mut rest)?;
                let at: UnixMillis = value.parse().map_err(|_| invalid(flag))?;
                if at < 0 {
                    return Err(invalid(flag));
                }
                parsed.restart_times.push(at);
            }
            _ => parsed.ui_args.push(argument),
        }
    }
    Ok(Startup::Run(parsed))
}

/// Set once [`early_startup`] ran in this process.
static EARLY_STARTUP_RAN: AtomicBool = AtomicBool::new(false);

/// The first call of every `main`: parses `args` (without the program name) and
/// answers what must be answered before anything else starts.
///
/// - `--print-env <marker>`: writes the dump on `stdout` and returns
///   `Break(ExitCode::SUCCESS)` (or `FAILURE` when `stdout` cannot be written), before
///   any logging, lock or UI.
/// - A command line that cannot be parsed: writes the error and [`USAGE`] on `stderr`
///   and returns `Break` with exit code 2.
/// - Otherwise: `Continue` with the parsed arguments.
pub fn early_startup(
    args: impl IntoIterator<Item = OsString>,
    stdout: &mut impl Write,
    stderr: &mut impl Write,
) -> ControlFlow<ExitCode, CliArgs> {
    EARLY_STARTUP_RAN.store(true, Ordering::SeqCst);
    match parse(args) {
        Ok(Startup::Run(parsed)) => ControlFlow::Continue(parsed),
        Ok(Startup::PrintEnv { marker }) => {
            let written = print_env(&marker, stdout).and_then(|()| stdout.flush());
            ControlFlow::Break(match written {
                Ok(()) => ExitCode::SUCCESS,
                Err(_) => ExitCode::FAILURE,
            })
        }
        Err(error) => {
            // Best effort: nothing else can report a broken stderr this early.
            let _ = writeln!(stderr, "error: {error}\n\n{USAGE}");
            ControlFlow::Break(ExitCode::from(2))
        }
    }
}

/// Whether [`early_startup`] ran in this process, so that `--print-env` is answered
/// by this binary and the login shell can run it safely.
pub fn early_startup_ran() -> bool {
    EARLY_STARTUP_RAN.load(Ordering::SeqCst)
}

/// Answers `--print-env <marker>` on `out` with the environment of this process
/// (variables that are not UTF-8 are skipped, and so is the variable the reader sets
/// for the rc files, [`crate::login_env::RESOLVING_ENV_VAR`]).
pub fn print_env(marker: &str, out: &mut impl Write) -> std::io::Result<()> {
    crate::env::print_env(marker, out)
}

/// Looks for `--print-env` before any `--`, and checks its marker.
fn find_print_env(args: &[OsString]) -> Result<Option<String>, CliError> {
    let mut rest = args.iter().cloned();
    while let Some(argument) = rest.next() {
        let Some(text) = argument.to_str() else {
            continue;
        };
        if text == "--" {
            break;
        }
        let (flag, inline_value) = split_flag(text);
        if flag == PRINT_ENV_FLAG {
            let marker = take_text(flag, inline_value, &mut rest)?;
            if !crate::env::is_valid_marker(&marker) {
                return Err(invalid(flag));
            }
            return Ok(Some(marker));
        }
    }
    Ok(None)
}

/// Splits `--flag=value` into the flag and its inline value. A text without `=` is
/// all flag.
fn split_flag(text: &str) -> (&str, Option<&str>) {
    if text.starts_with("--")
        && let Some((flag, value)) = text.split_once('=')
    {
        return (flag, Some(value));
    }
    (text, None)
}

/// The value of `flag`: the inline one, else the next argument (which must not be
/// another flag).
fn take_value(
    flag: &str,
    inline_value: Option<&str>,
    rest: &mut impl Iterator<Item = OsString>,
) -> Result<OsString, CliError> {
    if let Some(value) = inline_value {
        return Ok(OsString::from(value));
    }
    match rest.next() {
        Some(value) if !looks_like_flag(&value) => Ok(value),
        _ => Err(CliError::MissingValue {
            flag: flag.to_string(),
        }),
    }
}

/// Like [`take_value`], for a value that must be UTF-8.
fn take_text(
    flag: &str,
    inline_value: Option<&str>,
    rest: &mut impl Iterator<Item = OsString>,
) -> Result<String, CliError> {
    take_value(flag, inline_value, rest)?
        .into_string()
        .map_err(|_| invalid(flag))
}

/// Whether `value` starts with `--` (a flag, not a value).
fn looks_like_flag(value: &OsStr) -> bool {
    value.as_encoded_bytes().starts_with(b"--")
}

/// [`CliError::InvalidValue`] for `flag`.
fn invalid(flag: &str) -> CliError {
    CliError::InvalidValue {
        flag: flag.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MARKER: &str = "0123456789abcdef0123456789abcdef";

    fn parse_strs(args: &[&str]) -> Result<Startup, CliError> {
        parse(args.iter().map(OsString::from))
    }

    fn run(args: &[&str]) -> CliArgs {
        match parse_strs(args) {
            Ok(Startup::Run(parsed)) => parsed,
            other => panic!("expected Run, got {other:?}"),
        }
    }

    #[test]
    fn empty_command_line_gives_the_defaults() {
        assert_eq!(run(&[]), CliArgs::default());
        assert_eq!(run(&[]).log_level, LogLevel::Info);
    }

    #[test]
    fn every_flag_is_parsed_in_both_forms() {
        let parsed = run(&[
            "--kubeconfig",
            "/fixtures/a.yaml",
            "--kubeconfig=/fixtures/b.yaml",
            "--context",
            "first",
            "--context=prod-eu",
            "--log-level=debug",
            "--restart-count",
            "2",
        ]);
        assert_eq!(
            parsed.kubeconfig,
            vec![
                PathBuf::from("/fixtures/a.yaml"),
                PathBuf::from("/fixtures/b.yaml")
            ]
        );
        assert_eq!(parsed.context.as_deref(), Some("prod-eu"));
        assert_eq!(parsed.log_level, LogLevel::Debug);
        assert_eq!(parsed.restart_count, 2);
        assert!(parsed.ui_args.is_empty());
    }

    #[test]
    fn unknown_flags_go_to_the_ui_in_order() {
        let parsed = run(&[
            "--open-picker",
            "--lang",
            "fr",
            "--live",
            "--window",
            "1280x800",
        ]);
        let ui: Vec<&str> = parsed.ui_args.iter().filter_map(|a| a.to_str()).collect();
        assert_eq!(
            ui,
            [
                "--open-picker",
                "--lang",
                "fr",
                "--live",
                "--window",
                "1280x800"
            ]
        );
    }

    #[test]
    fn double_dash_stops_the_shell_parser() {
        let parsed = run(&["--", "--context", "x", "--print-env", MARKER]);
        assert_eq!(parsed.context, None);
        let ui: Vec<&str> = parsed.ui_args.iter().filter_map(|a| a.to_str()).collect();
        assert_eq!(ui, ["--", "--context", "x", "--print-env", MARKER]);
    }

    #[test]
    fn print_env_wins_over_every_other_flag() {
        let startup = parse_strs(&[
            "--context",
            "x",
            "--log-level",
            "bogus",
            "--print-env",
            MARKER,
        ]);
        assert_eq!(
            startup,
            Ok(Startup::PrintEnv {
                marker: MARKER.to_string()
            })
        );
        let inline = parse_strs(&[&format!("--print-env={MARKER}")]);
        assert!(matches!(inline, Ok(Startup::PrintEnv { .. })));
    }

    #[test]
    fn print_env_needs_a_valid_marker() {
        assert_eq!(
            parse_strs(&["--print-env"]),
            Err(CliError::MissingValue {
                flag: "--print-env".to_string()
            })
        );
        for marker in ["short", "has space 0123456789abcdef", "0123456789abcdef!"] {
            assert_eq!(
                parse_strs(&["--print-env", marker]),
                Err(CliError::InvalidValue {
                    flag: "--print-env".to_string()
                }),
                "{marker}"
            );
        }
    }

    #[test]
    fn invalid_values_are_reported_with_their_flag() {
        let cases: [(&[&str], CliError); 8] = [
            (
                &["--context"],
                CliError::MissingValue {
                    flag: "--context".into(),
                },
            ),
            (
                &["--context", " "],
                CliError::InvalidValue {
                    flag: "--context".into(),
                },
            ),
            (
                &["--context= \t"],
                CliError::InvalidValue {
                    flag: "--context".into(),
                },
            ),
            (
                &["--context", "--log-level"],
                CliError::MissingValue {
                    flag: "--context".into(),
                },
            ),
            (
                &["--context="],
                CliError::InvalidValue {
                    flag: "--context".into(),
                },
            ),
            (
                &["--kubeconfig="],
                CliError::InvalidValue {
                    flag: "--kubeconfig".into(),
                },
            ),
            (
                &["--log-level", "loud"],
                CliError::InvalidValue {
                    flag: "--log-level".into(),
                },
            ),
            (
                &["--restart-count", "-1"],
                CliError::InvalidValue {
                    flag: "--restart-count".into(),
                },
            ),
        ];
        for (args, expected) in cases {
            assert_eq!(parse_strs(args), Err(expected), "{args:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_arguments_are_kept() {
        use std::os::unix::ffi::OsStringExt;
        let odd = OsString::from_vec(vec![b'/', 0xff, b'x']);
        let startup = parse(vec![
            OsString::from("--kubeconfig"),
            odd.clone(),
            odd.clone(),
        ]);
        let Ok(Startup::Run(parsed)) = startup else {
            panic!("expected Run");
        };
        assert_eq!(parsed.kubeconfig, vec![PathBuf::from(odd.clone())]);
        assert_eq!(parsed.ui_args, vec![odd]);
        // A context name must be text.
        let context = parse(vec![
            OsString::from("--context"),
            OsString::from_vec(vec![0xff]),
        ]);
        assert_eq!(
            context,
            Err(CliError::InvalidValue {
                flag: "--context".into()
            })
        );
    }

    /// The parsed arguments of `args`.
    fn reparse(args: &[OsString]) -> CliArgs {
        match parse(args.iter().cloned()) {
            Ok(Startup::Run(parsed)) => parsed,
            other => panic!("expected Run, got {other:?}"),
        }
    }

    /// 2026-11-15T08:30:00Z.
    const AT: UnixMillis = 1_794_731_400_000;
    const MINUTE: UnixMillis = 60 * 1_000;

    #[test]
    fn relaunch_args_parse_back_with_one_more_restart() {
        let first = run(&[
            "--kubeconfig",
            "/fixtures/a.yaml",
            "--context",
            "prod",
            "--added-kubeconfig",
            "/fixtures/added one.yaml",
            "--added-kubeconfig=/fixtures/added-two.yaml",
            "--log-level",
            "trace",
        ]);
        assert_eq!(
            first.added_kubeconfigs,
            [
                PathBuf::from("/fixtures/added one.yaml"),
                PathBuf::from("/fixtures/added-two.yaml")
            ]
        );
        assert_eq!(
            parse_strs(&["--added-kubeconfig="]),
            Err(CliError::InvalidValue {
                flag: "--added-kubeconfig".into()
            })
        );
        let again = reparse(&first.relaunch_args(AT));
        assert_eq!(again.restart_count, 1);
        assert_eq!(again.restart_times, vec![AT]);
        assert_eq!(
            CliArgs {
                restart_count: 0,
                restart_times: Vec::new(),
                ..again.clone()
            },
            first
        );
        let third = reparse(&again.relaunch_args(AT + MINUTE));
        assert_eq!(third.restart_count, 2);
        assert_eq!(third.restart_times, vec![AT, AT + MINUTE]);
    }

    #[test]
    fn restart_at_is_repeatable_and_checked() {
        let parsed = run(&["--restart-count=2", "--restart-at", "5", "--restart-at=7"]);
        assert_eq!(parsed.restart_times, vec![5, 7]);
        for value in ["-1", "soon", ""] {
            assert_eq!(
                parse_strs(&[&format!("--restart-at={value}")]),
                Err(CliError::InvalidValue {
                    flag: "--restart-at".into()
                }),
                "{value}"
            );
        }
    }

    #[test]
    fn the_relaunched_process_learns_the_decision_of_its_parent() {
        let mut args = run(&[]);
        assert_eq!(args.restart_decision(), None);
        let expected = [
            RestartDecision::FromSnapshot,
            RestartDecision::FromEmptyCache,
            RestartDecision::FromEmptyCache,
            RestartDecision::StayOffline,
        ];
        for (step, decision) in (0..).zip(expected) {
            let now = AT + step * MINUTE;
            assert_eq!(args.next_restart(now), decision, "panic {step}");
            args = reparse(&args.relaunch_args(now));
            assert_eq!(args.restart_decision(), Some(decision), "restart {step}");
        }
    }

    #[test]
    fn old_restarts_leave_the_chain() {
        let mut args = run(&[]);
        for step in 0..3 {
            args = reparse(&args.relaunch_args(AT + step * MINUTE));
        }
        assert_eq!(args.restart_count, 3);
        assert_eq!(
            args.next_restart(AT + 3 * MINUTE),
            RestartDecision::StayOffline
        );
        // Long after: the chain empties and the next panic starts from the snapshot.
        let later = AT + 3 * MINUTE + crate::panic::RESTART_WINDOW_MS;
        assert_eq!(args.next_restart(later), RestartDecision::FromSnapshot);
        let relaunched = reparse(&args.relaunch_args(later));
        assert_eq!(relaunched.restart_count, 1);
        assert_eq!(relaunched.restart_times, vec![later]);
        assert_eq!(
            relaunched.restart_decision(),
            Some(RestartDecision::FromSnapshot)
        );
    }

    #[test]
    fn a_restart_count_without_times_is_never_forgotten() {
        let args = run(&["--restart-count", "3"]);
        assert_eq!(
            args.next_restart(AT + 100 * crate::panic::RESTART_WINDOW_MS),
            RestartDecision::StayOffline
        );
        let relaunched = reparse(&args.relaunch_args(AT));
        assert_eq!(relaunched.restart_count, 4);
        assert_eq!(relaunched.restart_times, vec![AT]);
        assert_eq!(
            relaunched.restart_decision(),
            Some(RestartDecision::StayOffline)
        );
        assert_eq!(
            run(&["--restart-count", "1"]).restart_decision(),
            Some(RestartDecision::FromSnapshot)
        );
    }

    #[test]
    fn early_startup_answers_print_env_and_errors() {
        let mut out = Vec::new();
        let mut err = Vec::new();
        let flow = early_startup(
            [
                OsString::from("--context=kind-s1"),
                OsString::from(format!("--print-env={MARKER}")),
            ],
            &mut out,
            &mut err,
        );
        assert_eq!(flow, ControlFlow::Break(ExitCode::SUCCESS));
        assert!(err.is_empty());
        // The dump itself holds the environment of the test: only its frame is checked.
        assert!(out.starts_with(format!("{MARKER}:begin\0").as_bytes()));
        assert!(out.ends_with(format!("{MARKER}:end\0").as_bytes()));
        assert!(early_startup_ran());

        let mut out = Vec::new();
        let mut err = Vec::new();
        let flow = early_startup([OsString::from("--context")], &mut out, &mut err);
        assert_eq!(flow, ControlFlow::Break(ExitCode::from(2)));
        assert!(out.is_empty());
        let text = String::from_utf8_lossy(&err);
        assert!(text.contains("--context needs a value"), "{text}");
        assert!(text.contains("Usage:"), "{text}");

        let mut out = Vec::new();
        let flow = early_startup(
            [OsString::from("--context=kind-s1")],
            &mut out,
            &mut Vec::new(),
        );
        let ControlFlow::Continue(parsed) = flow else {
            panic!("expected Continue");
        };
        assert_eq!(parsed.context.as_deref(), Some("kind-s1"));
        assert!(out.is_empty());
    }
}
