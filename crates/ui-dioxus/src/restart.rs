//! The startup guard of live mode and the relaunch after a core panic.
//!
//! `main` takes the guard of [`kd_shell::app_startup::guard`] before the window opens
//! (instance lock, panic report hook, restart decision) and leaves it here with the
//! command line: the window loop never returns on macOS, so the guard lives as long as
//! the process. When the core stops by a panic (the wake loop sees
//! [`crate::source::Source::core_stopped`], or `main` catches a panic while the host
//! starts), [`relaunch_after_core_stop`] cleans up, starts this program again with the
//! restart chain, on the context shown, with every kubeconfig file opened in the app
//! (the remembered ones included), and ends this process.

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use kd_shell::app_startup::{StartupGuard, relaunch_after_core_panic};
use kd_shell::cli::CliArgs;

use crate::source::Source;

/// How long the relaunch waits for the host to stop (its exec plugin is killed then).
const STOP_WAIT: Duration = Duration::from_secs(3);

/// The guard of this process and the command line it was started with.
static KEPT: Mutex<Option<(StartupGuard, CliArgs)>> = Mutex::new(None);

fn kept() -> MutexGuard<'static, Option<(StartupGuard, CliArgs)>> {
    KEPT.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How many restarts after a crash led to this process (`--restart-count`; 0 when no
/// guard is kept, in tests), for the diagnostic report.
pub fn restart_count() -> u32 {
    kept().as_ref().map_or(0, |(_, args)| args.restart_count)
}

/// Keeps the guard (and so the instance lock) for the life of the process. `args` is
/// the command line as the shell read it, UI arguments included, so a relaunch keeps
/// every flag.
pub fn keep(guard: StartupGuard, args: CliArgs) {
    *kept() = Some((guard, args));
}

/// After the core stopped by a panic: clears a copied Secret value from the clipboard,
/// stops the host of `source` (at most `STOP_WAIT`: its exec plugin is killed), then
/// starts this program again on `context` (the context shown, which differs from
/// `--context` after a switch in the app), with every kubeconfig file opened in the app
/// (`--added-kubeconfig`, the remembered ones included: the context may come from one of
/// them, and a write of the preferences may have failed), and exits this process.
///
/// Returns only when no guard is kept (tests): nothing is relaunched. With a
/// guard it never returns, even when the new process cannot start: the instance lock is
/// already released then, and a window without its lock must not go on.
pub fn relaunch_after_core_stop(source: Option<&Source>, context: Option<&str>) {
    let Some((guard, args)) = kept().take() else {
        return;
    };
    // `exit` runs no destructor: what they would do is done here.
    crate::clipboard::clear_on_quit();
    let args = next_args(args, source, context);
    if let Some(source) = source {
        stop_host(source);
    }
    match relaunch_after_core_panic(guard, &args) {
        Ok(_) => {}
        // kd-shell logged the relaunch; the app has no logger of its own.
        Err(error) => eprintln!("kd-dioxus: the app could not relaunch itself ({error})"),
    }
    std::process::exit(1);
}

/// The command line of the relaunch: `args` (this process's), with exactly the
/// kubeconfig files opened in the app of `source` now (`--added-kubeconfig`: a file
/// forgotten in this process is not passed on, even when this process got it from its
/// own `--added-kubeconfig`), and on `context` when one is shown. Without a source (a
/// panic while the host starts), the files of this process's command line.
fn next_args(mut args: CliArgs, source: Option<&Source>, context: Option<&str>) -> CliArgs {
    if let Some(source) = source {
        args.added_kubeconfigs = source.added_kubeconfigs();
    }
    if let Some(context) = context {
        args.context = Some(context.to_string());
    }
    args
}

/// Stops the host of `source` on another thread, waiting [`STOP_WAIT`] at most (a
/// blocked DNS lookup can hold the I/O runtime).
fn stop_host(source: &Source) {
    let source = source.clone();
    let (done, wait) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("kd-stop".to_string())
        .spawn(move || {
            source.stop_host();
            let _ = done.send(());
        });
    if spawned.is_ok() {
        let _ = wait.recv_timeout(STOP_WAIT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A process relaunched with `--added-kubeconfig F` in which F is then forgotten:
    /// its own relaunch no longer passes F (the forget holds), and passes it while it is
    /// still opened in the app.
    #[test]
    fn a_file_forgotten_after_a_relaunch_is_not_passed_on() {
        let dir = tempfile::tempdir().expect("a temp folder");
        let root = dir.path();
        let kubeconfig = |name: &str| {
            format!(
                "apiVersion: v1\nkind: Config\nclusters:\n  - name: c-{name}\n    cluster:\n      server: https://127.0.0.1:9\ncontexts:\n  - name: {name}\n    context:\n      cluster: c-{name}\n      user: u-{name}\nusers:\n  - name: u-{name}\n    user:\n      token: kd-witness-token\n"
            )
        };
        let main = root.join("config.yaml");
        std::fs::write(&main, kubeconfig("prod-eu-west")).expect("write");
        let opened = root.join("kwok-lab.yaml");
        std::fs::write(&opened, kubeconfig("kind-kwok-lab")).expect("write");
        // This process: relaunched with the file opened in the previous one.
        let args = CliArgs {
            kubeconfig: vec![main.clone()],
            added_kubeconfigs: vec![opened.clone()],
            ..CliArgs::default()
        };
        let dirs = kd_shell::settings::AppDirs {
            config: root.join("app-config"),
            data: root.join("app-data"),
            cache: root.join("app-cache"),
            logs: root.join("app-logs"),
        };
        let preferences = dirs.preferences_file();
        let mut config = kd_shell::LiveConfig::new(
            dirs,
            kd_shell::PluginEnv::Fixed(vec![("PATH".to_string(), "/nonexistent".to_string())]),
        );
        config.kubeconfig_flags = args.kubeconfig.clone();
        config.added_kubeconfigs = args.added_kubeconfigs.clone();
        config.preferences = Some(kd_shell::settings::PreferencesWriter::new(
            preferences.clone(),
        ));
        let (choice, decision) = kd_shell::launch::plan(config);
        assert_eq!(decision.context(), None);
        let source = Source::start(choice).expect("the no-context start");
        let flags = |args: &CliArgs| -> Vec<std::ffi::OsString> {
            args.relaunch_args(1_764_000_000_000)
                .into_iter()
                .skip_while(|arg| arg.to_str() != Some("--added-kubeconfig"))
                .take_while(|arg| !arg.to_str().is_some_and(|text| text.starts_with("--log")))
                .collect()
        };
        // Still opened: passed on once.
        let before = next_args(args.clone(), Some(&source), None);
        assert_eq!(
            flags(&before),
            ["--added-kubeconfig".into(), opened.clone().into_os_string()]
        );
        // Forgotten: the next relaunch passes no file, on the context shown.
        source.forget_kubeconfig_file(&opened);
        assert!(source.added_kubeconfigs().is_empty());
        let after = next_args(args.clone(), Some(&source), Some("prod-eu-west"));
        assert!(after.added_kubeconfigs.is_empty());
        let relaunch = after.relaunch_args(1_764_000_000_000);
        assert!(
            !relaunch
                .iter()
                .any(|arg| arg.to_str() == Some("--added-kubeconfig")),
            "{relaunch:?}"
        );
        assert!(
            relaunch
                .iter()
                .any(|arg| arg.to_str() == Some("--context=prod-eu-west")),
            "{relaunch:?}"
        );
        assert!(opened.exists(), "the file on disk is never touched");
        // Without a source (a panic while the host starts): this command line's files.
        assert_eq!(next_args(args.clone(), None, None), args);
        assert!(source.frame().no_context());
    }
}
