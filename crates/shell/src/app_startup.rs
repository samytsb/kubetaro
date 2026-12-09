//! What a UI `main` calls once [`crate::cli::early_startup`] returned its arguments:
//! the single-instance lock, the panic report hook, the restart decision of a
//! relaunched process, and the relaunch after a core panic.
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
//!     # let dirs: kd_shell::settings::AppDirs = unimplemented!();
//!     // `dirs` from `LiveConfig::from_process` (or `settings::app_dirs`); start the file
//!     // logs first so that the lock and the restart are logged.
//!     let startup = match kd_shell::app_startup::guard(&args, &dirs) {
//!         Ok(startup) => startup,
//!         Err(error) => {
//!             // `store.locked`: another window is open. Render `error.code()` with
//!             // the catalog, then exit.
//!             eprintln!("{error}");
//!             return ExitCode::from(1);
//!         }
//!     };
//!     if let Some((code, params)) = startup.notice() {
//!         // "Le moteur a redémarré · rapport : …" or "… l'app reste hors ligne":
//!         // show it in the banner slot.
//!         # let _ = (code, params);
//!     }
//!     // Too many restarts in 10 minutes: stay offline, start no live host.
//!     let start_engine = startup.may_start_engine();
//!     // ... start the host (when `start_engine`) and run the window; `run_window`
//!     // returns when the window closes, or when the host reports a core panic
//!     // (`HostError::EnginePanicked`, or `HostPhase::Stopped` that nobody asked for).
//!     # let run_window = |_start_engine: bool| false;
//!     let core_panicked = run_window(start_engine);
//!     if core_panicked {
//!         // A new process takes over (with `--restart-count`); this one leaves.
//!         let _ = kd_shell::app_startup::relaunch_after_core_panic(startup, &args);
//!         return ExitCode::from(1);
//!     }
//!     ExitCode::SUCCESS
//! }
//! ```
//!
//! # Rules
//!
//! - **Lock.** A normal start takes the lock without waiting; a relaunched process
//!   (`--restart-count` above 0) waits up to [`crate::lock::RELAUNCH_LOCK_WAIT`] for the
//!   process it replaces. `--print-env` never gets here ([`crate::cli::early_startup`]
//!   answered it).
//! - **Panic hook.** [`crate::panic::install_panic_hook`] with the logs folder, once per
//!   process (a second [`guard`] keeps the first hook).
//! - **Restarts.** After a core panic the process relaunches itself with the same
//!   flags and an updated restart chain ([`crate::cli::CliArgs::relaunch_args`]). The
//!   relaunched process reads the decision in [`StartupGuard::restart_decision`]:
//!   1. first restart: from the snapshot ([`RestartDecision::FromSnapshot`]);
//!   2. second and third: from an empty cache, the store partitions moved to
//!      `<cache>/quarantine/partitions-<unix-ms>` ([`RestartDecision::FromEmptyCache`],
//!      done by [`guard`]);
//!   3. a fourth panic within 10 minutes: offline ([`RestartDecision::StayOffline`]):
//!      the window opens with `generic.engine_offline` and no engine runs, so there is
//!      no relaunch loop. A process that started offline is never relaunched again.
//!
//!   Every partition moves, not only the one of the context in use: the relaunched
//!   process cannot tell which partition fed the engine that panicked before it reads
//!   the kubeconfig, and one context runs per process in v0.1. The quarantined folders
//!   are kept for the diagnostic report; nothing reads them again.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Once;

use kd_api::codes::param;
use kd_api::{Code, Params, UnixMillis};

use crate::cli::CliArgs;
use crate::lock::{InstanceLock, LockError, RELAUNCH_LOCK_WAIT};
use crate::panic::RestartDecision;
use crate::settings::AppDirs;

/// The folder of the store partitions inside the cache folder (the layout of the live
/// host: `<cache>/partitions/<partition key>/<sub>.sqlite`).
pub const PARTITIONS_DIR: &str = "partitions";

/// The folder, inside the cache folder, where [`quarantine_partitions`] moves them.
pub const QUARANTINE_DIR: &str = "quarantine";

/// The panic hook is installed once per process.
static PANIC_HOOK: Once = Once::new();

/// What [`guard`] set up; hold it for the life of the window (dropping it releases the
/// instance lock).
#[derive(Debug)]
pub struct StartupGuard {
    lock: InstanceLock,
    restart: Option<RestartDecision>,
    quarantined: Option<PathBuf>,
    notice: Option<(Code, Params)>,
}

impl StartupGuard {
    /// The instance lock.
    pub fn lock(&self) -> &InstanceLock {
        &self.lock
    }

    /// The decision that started this process: `None` on a normal start.
    pub fn restart_decision(&self) -> Option<RestartDecision> {
        self.restart
    }

    /// Where the store partitions were moved, after [`RestartDecision::FromEmptyCache`].
    pub fn quarantined(&self) -> Option<&Path> {
        self.quarantined.as_deref()
    }

    /// The notice to show after a restart: `generic.engine_restarted` (with the `path`
    /// of the newest panic report, when one was written) or `generic.engine_offline`
    /// (with the restart `count`). `None` on a normal start.
    pub fn notice(&self) -> Option<&(Code, Params)> {
        self.notice.as_ref()
    }

    /// Whether the engine may run: `false` after [`RestartDecision::StayOffline`] (the
    /// app stays offline with its notice; start no live host).
    pub fn may_start_engine(&self) -> bool {
        self.restart != Some(RestartDecision::StayOffline)
    }
}

/// Installs the panic report hook, takes the instance lock and applies the restart
/// decision of a relaunched process (see the module rules). `dirs` are the app folders
/// (logs for the reports, data for the lock, cache for the quarantine).
///
/// Fails only when the lock is not taken (`store.locked`: another instance runs,
/// `store.permission_denied` or `store.io`); the UI renders [`LockError::code`] and
/// exits. A quarantine that fails is logged and the start goes on: the restart limit
/// still ends a panic loop.
pub fn guard(args: &CliArgs, dirs: &AppDirs) -> Result<StartupGuard, LockError> {
    guard_at(args, dirs, crate::clock::system_now())
}

/// [`guard`] at the time `now` (the name of the quarantine folder; tests).
pub fn guard_at(
    args: &CliArgs,
    dirs: &AppDirs,
    now: UnixMillis,
) -> Result<StartupGuard, LockError> {
    let logs = dirs.logs.clone();
    PANIC_HOOK.call_once(move || crate::panic::install_panic_hook(logs));

    let lock_file = dirs.lock_file();
    let lock = if args.restart_count > 0 {
        InstanceLock::acquire_waiting(&lock_file, RELAUNCH_LOCK_WAIT)?
    } else {
        InstanceLock::acquire(&lock_file)?
    };

    let restart = args.restart_decision();
    let mut quarantined = None;
    if restart == Some(RestartDecision::FromEmptyCache) {
        match quarantine_partitions(dirs, now) {
            Ok(moved) => {
                if let Some(folder) = &moved {
                    tracing::warn!(folder = %folder.display(), "store partitions quarantined after a core panic");
                }
                quarantined = moved;
            }
            Err(error) => {
                tracing::error!(error = %error.kind(), "store partitions not quarantined");
            }
        }
    }
    let notice = restart.map(|decision| restart_notice(decision, args, dirs));
    if let Some(decision) = restart {
        tracing::warn!(
            ?decision,
            restarts = args.restart_count,
            "relaunched after a core panic"
        );
    }
    Ok(StartupGuard {
        lock,
        restart,
        quarantined,
        notice,
    })
}

/// The notice of a restart decision.
fn restart_notice(decision: RestartDecision, args: &CliArgs, dirs: &AppDirs) -> (Code, Params) {
    let mut params = Params::new();
    match decision {
        RestartDecision::FromSnapshot | RestartDecision::FromEmptyCache => {
            if let Some(report) = crate::panic::panic_reports(&dirs.logs).first() {
                params.insert(param::PATH.to_string(), report.display().to_string());
            }
        }
        RestartDecision::StayOffline => {
            params.insert(param::COUNT.to_string(), args.restart_count.to_string());
        }
    }
    (decision.code(), params)
}

/// Moves `<cache>/partitions` to `<cache>/quarantine/partitions-<now>` (`-2`, `-3`...
/// when that name is taken). `Ok(None)` when there is no partition folder.
pub fn quarantine_partitions(dirs: &AppDirs, now: UnixMillis) -> io::Result<Option<PathBuf>> {
    let partitions = dirs.cache.join(PARTITIONS_DIR);
    if !partitions.exists() {
        return Ok(None);
    }
    let folder = dirs.cache.join(QUARANTINE_DIR);
    crate::settings::create_private_dir(&folder)?;
    for attempt in 1..=100u32 {
        let name = if attempt == 1 {
            format!("{PARTITIONS_DIR}-{now}")
        } else {
            format!("{PARTITIONS_DIR}-{now}-{attempt}")
        };
        let target = folder.join(name);
        if target.exists() {
            continue;
        }
        std::fs::rename(&partitions, &target)?;
        return Ok(Some(target));
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "too many quarantined partition folders at this time",
    ))
}

/// What [`relaunch_after_core_panic`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Relaunch {
    /// A new process started; this one must exit now. `decision` is what the new
    /// process will do ([`StartupGuard::restart_decision`] there).
    Started {
        /// The decision of the new process.
        decision: RestartDecision,
    },
    /// No new process: this one already started offline after too many restarts.
    NotRelaunched,
}

/// After a core panic: releases the lock and starts this program again with the same
/// flags and the restart chain ([`CliArgs::relaunch_args`]). The caller exits right
/// after. The program is [`std::env::current_exe`], read just before the spawn, after
/// [`relaunch_with`] killed the port-forwards (they die even when it cannot be read);
/// the new process inherits the environment and the standard streams.
pub fn relaunch_after_core_panic(guard: StartupGuard, args: &CliArgs) -> io::Result<Relaunch> {
    relaunch_with(guard, args, crate::clock::system_now(), |next_args| {
        let program = std::env::current_exe()?;
        Command::new(&program).args(next_args).spawn().map(drop)
    })
}

/// [`relaunch_after_core_panic`] with the panic time and the way the new process is
/// started given by the caller (tests). `spawn` receives the arguments of the new
/// process, after the lock was released. The port-forwards of this process are killed
/// first, relaunched or not.
pub fn relaunch_with(
    guard: StartupGuard,
    args: &CliArgs,
    panic_at: UnixMillis,
    spawn: impl FnOnce(&[OsString]) -> io::Result<()>,
) -> io::Result<Relaunch> {
    crate::port_forward::stop_all();
    if !guard.may_start_engine() {
        tracing::error!("core panic while offline after too many restarts: no relaunch");
        return Ok(Relaunch::NotRelaunched);
    }
    let decision = args.next_restart(panic_at);
    let next_args = args.relaunch_args(panic_at);
    // The new process waits for the lock; release it first.
    drop(guard);
    tracing::warn!(?decision, "relaunching after a core panic");
    spawn(&next_args)?;
    Ok(Relaunch::Started { decision })
}
