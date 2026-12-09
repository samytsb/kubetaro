//! `KUBECONFIG` for an app started from the Finder or the Dock.
//!
//! Such an app gets no `KUBECONFIG` from its own environment: with a list of files set
//! in the shell rc (several kubeconfig files merged as kubectl does), it would only see
//! `~/.kube/config`. The kubeconfig must be read as is, a multi-file `KUBECONFIG`
//! included, from the Dock too, so `main` reads it once from the login shell before
//! the host starts, through the same `--print-env` dump as the environment of exec
//! plugins ([`kd_core::auth::read_login_env`]: markers around the dump, stdin on
//! `/dev/null`, the process group killed after [`crate::login_env::LOGIN_ENV_TIMEOUT`]).
//!
//! Only `KUBECONFIG` is kept; the rest of the dump is dropped here (the plugin
//! environment is read again by the host, as before).

use std::ffi::OsString;

use kd_core::auth::{LoginEnvRequest, read_login_env};

use crate::login_env::LoginShellCommand;

/// Whether `main` must ask the login shell for `KUBECONFIG`: no `--kubeconfig` flag, no
/// `KUBECONFIG` in the process environment, and not started from a terminal (a
/// terminal already gave the environment of the shell).
pub(crate) fn wanted(flags_given: bool, process_value_set: bool, from_terminal: bool) -> bool {
    !flags_given && !process_value_set && !from_terminal
}

/// The `KUBECONFIG` of the user's login shell, or `None` when the shell does not answer
/// in time, fails, or sets none. Runs on its own thread with its own runtime: the
/// caller may be inside another runtime.
pub(crate) fn read(command: &LoginShellCommand) -> Option<OsString> {
    let request = LoginEnvRequest {
        shell: command.shell.clone(),
        app_binary: command.app_binary.clone(),
        timeout: command.timeout,
    };
    let reader = std::thread::Builder::new()
        .name("kd-login-kubeconfig".to_string())
        .spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .ok()?;
            let env = runtime.block_on(read_login_env(&request)).ok()?;
            env.expose("KUBECONFIG")
                .filter(|value| !value.is_empty())
                .map(OsString::from)
        })
        .ok()?;
    reader.join().ok().flatten()
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use super::*;

    fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("write");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        path
    }

    /// A fake login shell (rc noise, then the command) and a fake app that prints the
    /// dump with `KUBECONFIG` set to `value`.
    fn command(dir: &Path, value: &str) -> LoginShellCommand {
        let shell = script(
            dir,
            "fake-shell",
            "[ \"$1\" = -i ] && [ \"$2\" = -l ] && [ \"$3\" = -c ] || exit 64\n\
             echo 'Welcome!'\n\
             exec /bin/sh -c \"$4\"",
        );
        let app = script(
            dir,
            "fake-app",
            &format!(
                "[ \"$1\" = --print-env ] || exit 65\n\
                 printf '%s:begin\\000PATH=/usr/bin\\000KUBECONFIG={value}\\000%s:end\\000' \"$2\" \"$2\""
            ),
        );
        LoginShellCommand {
            shell,
            app_binary: app,
            timeout: Duration::from_secs(10),
        }
    }

    #[test]
    fn only_an_app_started_outside_a_terminal_without_kubeconfig_asks() {
        assert!(wanted(false, false, false));
        assert!(!wanted(true, false, false), "--kubeconfig given");
        assert!(!wanted(false, true, false), "KUBECONFIG already set");
        assert!(!wanted(false, false, true), "started from a terminal");
    }

    #[test]
    fn the_kubeconfig_of_the_login_shell_is_read() {
        let dir = tempfile::tempdir().expect("temporary directory");
        let files = "/home/me/.kube/config:/home/me/kube configs/prod.yaml";
        assert_eq!(
            read(&command(dir.path(), files)),
            Some(OsString::from(files))
        );
        let empty = tempfile::tempdir().expect("temporary directory");
        assert_eq!(read(&command(empty.path(), "")), None);
    }
}
