//! The login script: what runs in the system terminal for "Lancer dans un terminal".
//!
//! The host writes [`login_script`] into a temporary file exactly as it writes an exec
//! script (mode 0700, `O_EXCL`) and opens a terminal on it. The script:
//!
//! 1. deletes itself: at launch on macOS, at its exit on Linux ([`DeleteAt`]);
//! 2. exports `PATH`, the one exec plugins run with, so that the CLI resolves as the
//!    plugin did;
//! 3. prints its header, runs the login command (`aws sso login --profile dev`), then
//!    says to go back to the app and click "Réessayer", and waits for Enter.
//!
//! Nothing else goes in: no token, no plugin argument, no other environment value (the
//! profile is already a word of the command). Every word is quoted for a POSIX shell
//! ([`sh_quote`]); NUL and newline are refused ([`ExecScriptError::InvalidArgument`]).

use std::ffi::OsString;
use std::path::PathBuf;

use super::{DeleteAt, ExecScriptError, Script, os_bytes, sh_quote};

/// Everything the login script needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginPlan {
    /// The `PATH` of exec plugins (the resolved one, with the extra folders of the
    /// settings).
    pub path: Option<OsString>,
    /// The words of the login command, the program first (`aws`, `sso`, `login`, …).
    pub command: Vec<String>,
    /// Where the script lives (it deletes this path).
    pub script_path: PathBuf,
    /// When it deletes itself.
    pub delete_at: DeleteAt,
}

/// The lines the login script prints, from the catalog of the UI (kd-catalog).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LoginScriptTexts {
    /// The first line, with the command.
    pub header: String,
    /// After the command: go back to the app and click "Réessayer".
    pub retry: String,
    /// The prompt before the script waits for Enter.
    pub press_enter: String,
}

/// The login script of `plan` (a POSIX `sh` script, as bytes: paths may hold any byte).
pub fn login_script(
    plan: &LoginPlan,
    texts: &LoginScriptTexts,
) -> Result<Vec<u8>, ExecScriptError> {
    if plan.command.is_empty() {
        return Err(ExecScriptError::InvalidArgument);
    }
    let mut out = Script::default();
    out.line(b"#!/bin/sh");
    out.line(b"# Kubetaro login script: written for one terminal, deleted after use.");
    out.assign("kd_script", &os_bytes(plan.script_path.as_os_str()))?;
    match plan.delete_at {
        DeleteAt::Launch => out.line(b"rm -f -- \"$kd_script\""),
        DeleteAt::Exit => out.line(b"trap 'rm -f -- \"$kd_script\"' EXIT"),
    }
    out.line(b"trap 'exit 129' HUP");
    out.line(b"trap 'exit 130' INT");
    out.line(b"trap 'exit 143' TERM");
    if let Some(path) = &plan.path {
        out.export("PATH", &os_bytes(path))?;
    }
    out.print_line(&texts.header)?;
    let mut command = Vec::new();
    for (index, word) in plan.command.iter().enumerate() {
        if index > 0 {
            command.push(b' ');
        }
        command.extend(sh_quote(word.as_bytes())?);
    }
    out.line(&command);
    out.line(b"kd_status=$?");
    out.print_line(&texts.retry)?;
    out.raw(b"printf '%s ' ");
    out.line(&sh_quote(texts.press_enter.as_bytes())?);
    out.line(b"read kd_answer");
    out.line(b"exit \"$kd_status\"");
    Ok(out.bytes)
}
