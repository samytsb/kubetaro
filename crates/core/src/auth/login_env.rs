//! Reading the environment of the user's login shell, so
//! that exec plugins see the PATH and variables of a terminal even when the app was
//! started from the Dock.
//!
//! The shell runs `<app> --print-env <marker>` (the writer side lives in `kd-shell`);
//! the dump between the marker tokens is parsed with [`crate::live::parse_env_dump`].

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use thiserror::Error;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;

use crate::live::{ENV_DUMP_FLAG, RESOLVING_ENV_VAR, ResolvedEnv, parse_env_dump};

use super::process::{GroupKill, own_session, wipe};
use super::whole_seconds;

/// The largest login-shell output read (rc files may print a lot before the dump).
const MAX_LOGIN_OUTPUT_BYTES: usize = 4 * 1024 * 1024;

/// How long the shell may take to exit once the dump was read.
const EXIT_GRACE: Duration = Duration::from_millis(200);

/// Where and how to read the login-shell environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginEnvRequest {
    /// The user's shell (`$SHELL`), given by the caller.
    pub shell: PathBuf,
    /// The app binary to run with `--print-env`.
    pub app_binary: PathBuf,
    /// Set by the caller (3 s in kd-shell).
    pub timeout: Duration,
}

/// Why the login-shell environment could not be read. Not shown by itself: the auth
/// module falls back to the process environment and mentions it in
/// [`crate::live::AuthError::PluginNotFound`] (`path_source`).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum LoginEnvError {
    /// The shell did not answer in time.
    #[error("login shell did not answer in {seconds} s")]
    Timeout {
        /// The timeout.
        seconds: u64,
    },
    /// The shell could not be started.
    #[error("login shell could not be started")]
    SpawnFailed,
    /// The output holds no valid dump.
    #[error("login shell output holds no environment dump")]
    InvalidDump,
}

/// Reads the login-shell environment (runs in the background after the first display).
///
/// Runs `<shell> -i -l -c '<app> --print-env <marker>'` with stdin on `/dev/null`,
/// stderr discarded (rc noise, never logged), [`RESOLVING_ENV_VAR`]`=1` exported, in
/// a new session (no controlling terminal, so it never touches the terminal the app
/// may have been started from), killed whole at the timeout. The shell inherits the
/// environment of the app process (it needs `HOME` to find its rc files); the returned
/// environment does not hold [`RESOLVING_ENV_VAR`].
pub async fn read_login_env(request: &LoginEnvRequest) -> Result<ResolvedEnv, LoginEnvError> {
    let marker = random_marker().ok_or(LoginEnvError::SpawnFailed)?;
    let script = format!(
        "{} {ENV_DUMP_FLAG} {marker}",
        shell_quote(&request.app_binary)
    );
    let mut command = Command::new(&request.shell);
    command
        .args(["-i", "-l", "-c", &script])
        .env(RESOLVING_ENV_VAR, "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    own_session(&mut command);
    let mut child = command.spawn().map_err(|_| LoginEnvError::SpawnFailed)?;
    let mut group = GroupKill::new(child.id());
    let end_token = format!("{marker}:end\0");
    let stdout = child.stdout.take();
    let read = tokio::time::timeout(request.timeout, read_until(stdout, end_token.as_bytes()));
    let mut output = match read.await {
        Err(_) => {
            group.kill_now();
            return Err(LoginEnvError::Timeout {
                seconds: whole_seconds(request.timeout),
            });
        }
        Ok(None) => {
            group.kill_now();
            return Err(LoginEnvError::InvalidDump);
        }
        Ok(Some(output)) => output,
    };
    // The dump is complete; let the shell exit, or kill what is left of it.
    match tokio::time::timeout(EXIT_GRACE, child.wait()).await {
        Ok(Ok(_)) => group.disarm(),
        _ => group.kill_now(),
    }
    let parsed = parse_env_dump(&output, &marker);
    wipe(&mut output);
    let env = parsed.map_err(|_| LoginEnvError::InvalidDump)?;
    Ok(ResolvedEnv::from_pairs(
        env.iter_exposed()
            .filter(|(name, _)| *name != RESOLVING_ENV_VAR)
            .map(|(name, value)| (name.to_string(), value.to_string())),
    ))
}

/// Reads `reader` until `end` was seen (or to the end of the stream when it never
/// shows up). `None` when the output is too large, unreadable, or misses `end`.
async fn read_until(reader: Option<impl AsyncRead + Unpin>, end: &[u8]) -> Option<Vec<u8>> {
    let mut reader = reader?;
    let mut out = Vec::new();
    let mut chunk = [0_u8; 8192];
    loop {
        let read = match reader.read(&mut chunk).await {
            Ok(0) | Err(_) => {
                wipe(&mut out);
                return None;
            }
            Ok(read) => read,
        };
        if out.len() + read > MAX_LOGIN_OUTPUT_BYTES {
            wipe(&mut out);
            return None;
        }
        let search_from = out.len().saturating_sub(end.len());
        out.extend_from_slice(&chunk[..read]);
        if out[search_from..]
            .windows(end.len())
            .any(|window| window == end)
        {
            chunk.fill(0);
            return Some(out);
        }
    }
}

/// 32 random hex characters, the marker of one read.
fn random_marker() -> Option<String> {
    let mut bytes = [0_u8; 16];
    getrandom::fill(&mut bytes).ok()?;
    Some(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Quotes a path for `sh -c`: inside single quotes, a quote becomes `'\''`.
fn shell_quote(path: &Path) -> String {
    let text = path.to_string_lossy();
    format!("'{}'", text.replace('\'', r"'\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_quoted_for_sh() {
        assert_eq!(
            shell_quote(Path::new("/Applications/K D.app/bin")),
            "'/Applications/K D.app/bin'"
        );
        assert_eq!(shell_quote(Path::new("/a'b")), r"'/a'\''b'");
    }

    #[test]
    fn markers_are_valid_and_random() {
        let first = random_marker().expect("marker");
        assert_eq!(first.len(), 32);
        assert!(crate::live::env_dump::is_valid_marker(&first));
        assert_ne!(Some(first), random_marker());
    }
}
