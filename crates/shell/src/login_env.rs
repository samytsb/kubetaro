//! Where the environment of exec plugins comes from.
//!
//! An app started from the Dock or a desktop launcher does not get the `PATH` of the
//! user's terminal, so `aws`, `gcloud` or `kubelogin` would not be found. On macOS and
//! Linux the app therefore reads the environment of the user's login shell, in the
//! background after the first frame:
//!
//! ```text
//! $SHELL -i -l -c '<app binary> --print-env <marker>'
//! ```
//!
//! with stdin on `/dev/null`, two random markers around the dump (so that noisy rc
//! files do not matter), [`RESOLVING_ENV_VAR`]`=1` exported for the rc files, and a
//! [`LOGIN_ENV_TIMEOUT`] of 3 s. The auth module runs that command and parses the dump
//! (`read_login_env` in kd-core); this module only decides **what** to run, from values
//! given by the caller (it never reads the process environment itself). On Windows the
//! process (user) environment is used as is.
//!
//! Two guards stop a login shell from starting the app again and again:
//!
//! - inside a login-env read ([`RESOLVING_ENV_VAR`] already set in the app's own
//!   environment), [`env_source`] gives [`EnvSource::ProcessEnv`];
//! - [`checked_env_source`] also gives [`EnvSource::ProcessEnv`] when `main` did not
//!   call [`crate::cli::early_startup`]: such a binary would answer `--print-env` by
//!   opening a full instance (lock, window) instead of printing the dump.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::settings::Platform;

/// The longest wait for the login shell (3 s).
pub const LOGIN_ENV_TIMEOUT: Duration = Duration::from_secs(3);

/// Exported as `1` for the login shell, so that rc files can skip slow or interactive
/// parts. It never appears in the dump.
pub const RESOLVING_ENV_VAR: &str = crate::env::RESOLVING_ENV_VAR;

/// How to get the environment of exec plugins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnvSource {
    /// Run the login shell (macOS, Linux).
    LoginShell(LoginShellCommand),
    /// Use the environment of the process (Windows).
    ProcessEnv,
}

/// The login shell to run, and the app binary it runs with `--print-env`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginShellCommand {
    /// The user's shell: `$SHELL` when it is an absolute path, else the platform
    /// default ([`default_shell`]).
    pub shell: PathBuf,
    /// The app binary (`std::env::current_exe()` in `main`).
    pub app_binary: PathBuf,
    /// [`LOGIN_ENV_TIMEOUT`].
    pub timeout: Duration,
}

/// The environment source on `platform`, for the `$SHELL` value `shell_var`, the
/// [`RESOLVING_ENV_VAR`] value `resolving_var` of the app's own environment, and the
/// app binary `app_binary`.
///
/// When `resolving_var` is set (to any value), this process was itself started by a
/// login-env read: it never starts another login shell and gives
/// [`EnvSource::ProcessEnv`].
pub fn env_source(
    platform: Platform,
    shell_var: Option<&OsStr>,
    resolving_var: Option<&OsStr>,
    app_binary: &Path,
) -> EnvSource {
    if resolving_var.is_some() {
        return EnvSource::ProcessEnv;
    }
    match platform {
        Platform::Windows => EnvSource::ProcessEnv,
        Platform::MacOs | Platform::Linux => EnvSource::LoginShell(LoginShellCommand {
            shell: login_shell(platform, shell_var),
            app_binary: app_binary.to_path_buf(),
            timeout: LOGIN_ENV_TIMEOUT,
        }),
    }
}

/// [`env_source`] for this process, the one a host uses: also
/// [`EnvSource::ProcessEnv`] when `main` did not call [`crate::cli::early_startup`]
/// (see [`crate::cli::early_startup_ran`]), because the login shell would then start a
/// full instance of the app instead of a dump.
pub fn checked_env_source(
    platform: Platform,
    shell_var: Option<&OsStr>,
    resolving_var: Option<&OsStr>,
    app_binary: &Path,
) -> EnvSource {
    if !crate::cli::early_startup_ran() {
        tracing::warn!("login shell environment not read: this binary does not answer --print-env");
        return EnvSource::ProcessEnv;
    }
    env_source(platform, shell_var, resolving_var, app_binary)
}

/// The shell to run: `shell_var` when it is a non-empty absolute path, else
/// [`default_shell`].
pub fn login_shell(platform: Platform, shell_var: Option<&OsStr>) -> PathBuf {
    match shell_var.map(Path::new) {
        Some(shell) if shell.is_absolute() => shell.to_path_buf(),
        _ => default_shell(platform),
    }
}

/// The shell used when `$SHELL` is unset or not absolute: `/bin/zsh` on macOS (the
/// default shell since 10.15), `/bin/sh` elsewhere.
pub fn default_shell(platform: Platform) -> PathBuf {
    match platform {
        Platform::MacOs => PathBuf::from("/bin/zsh"),
        Platform::Linux | Platform::Windows => PathBuf::from("/bin/sh"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A path of Unix is not absolute on Windows.
    #[cfg(unix)]
    #[test]
    fn unix_platforms_run_the_login_shell() {
        let app = Path::new("/Applications/Kubetaro.app/Contents/MacOS/kubetaro");
        let source = env_source(
            Platform::MacOs,
            Some(OsStr::new("/opt/homebrew/bin/fish")),
            None,
            app,
        );
        assert_eq!(
            source,
            EnvSource::LoginShell(LoginShellCommand {
                shell: PathBuf::from("/opt/homebrew/bin/fish"),
                app_binary: app.to_path_buf(),
                timeout: Duration::from_secs(3),
            })
        );
    }

    #[test]
    fn a_missing_or_relative_shell_gives_the_default() {
        for shell in [None, Some(OsStr::new("")), Some(OsStr::new("zsh"))] {
            assert_eq!(
                login_shell(Platform::MacOs, shell),
                PathBuf::from("/bin/zsh")
            );
            assert_eq!(
                login_shell(Platform::Linux, shell),
                PathBuf::from("/bin/sh")
            );
        }
    }

    #[test]
    fn windows_uses_the_process_environment() {
        assert_eq!(
            env_source(
                Platform::Windows,
                Some(OsStr::new("/bin/bash")),
                None,
                Path::new("C:/k.exe")
            ),
            EnvSource::ProcessEnv
        );
    }

    #[test]
    fn a_login_env_read_never_starts_another_one() {
        let app = Path::new("/opt/kubetaro/bin/kubetaro");
        for platform in [Platform::MacOs, Platform::Linux] {
            for value in ["1", ""] {
                assert_eq!(
                    env_source(
                        platform,
                        Some(OsStr::new("/bin/zsh")),
                        Some(OsStr::new(value)),
                        app
                    ),
                    EnvSource::ProcessEnv,
                    "{platform:?} {value:?}"
                );
            }
        }
    }

    #[test]
    fn the_resolving_variable_is_the_one_of_the_reader() {
        assert_eq!(RESOLVING_ENV_VAR, "KUBETARO_RESOLVING_ENV");
    }
}
