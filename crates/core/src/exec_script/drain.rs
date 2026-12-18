//! The drain script: what runs in the system terminal for "Drainer…" of a Node.
//!
//! The host writes [`drain_script`] into a temporary file exactly as it writes an exec
//! script (mode 0700, `O_EXCL`) and opens a terminal on it. The script:
//!
//! 1. deletes itself: at launch on macOS, at its exit on Linux ([`DeleteAt`]);
//! 2. sets the same environment as an exec script: the environment from before AppRun,
//!    `PATH`, `KUBECONFIG` (the files the app loaded) and the identity variables;
//! 3. prints its header, runs `<absolute kubectl> --context=<ctx> drain <node>
//!    --ignore-daemonsets --delete-emptydir-data` ([`drain_args`]: kubectl cordons the
//!    Node, then evicts its Pods, and asks nothing), then waits for Enter so that its
//!    output stays on screen, and exits with the status of kubectl.
//!
//! The app itself sends nothing to the cluster for a drain. Every value is quoted for a
//! POSIX shell ([`sh_quote`]); NUL and newline are refused
//! ([`ExecScriptError::InvalidArgument`]), and so is a Node name that is empty or starts
//! with `-` (it could be read as an option).

use std::ffi::OsString;
use std::path::PathBuf;

use kd_api::protected::DRAIN_FLAGS;

use super::{
    DeleteAt, EnvChange, ExecScriptError, Script, kubeconfig_value, os_bytes, quoted_line,
    sh_quote, sh_word,
};

/// Everything the drain script needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrainPlan {
    /// The absolute path of kubectl, found on the resolved PATH.
    pub kubectl: PathBuf,
    /// The kubeconfig files the app loaded, in merge order (`KUBECONFIG`).
    pub kubeconfig: Vec<PathBuf>,
    /// The resolved `PATH` (with the extra folders of the settings).
    pub path: Option<OsString>,
    /// The identity variables to export, with their resolved value.
    pub identity: Vec<(String, String)>,
    /// The environment changes that undo AppRun.
    pub env_changes: Vec<EnvChange>,
    /// The context name (`--context=`).
    pub context: String,
    /// The Node.
    pub node: String,
    /// Where the script lives (it deletes this path).
    pub script_path: PathBuf,
    /// When it deletes itself.
    pub delete_at: DeleteAt,
}

/// The lines the drain script prints, from the catalog of the UI (kd-catalog).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DrainScriptTexts {
    /// The first line.
    pub header: String,
    /// The prompt before the script waits for Enter.
    pub press_enter: String,
}

/// The arguments of kubectl (without the program): `--context=<ctx> drain <node>
/// --ignore-daemonsets --delete-emptydir-data`. A Node name that is empty or starts
/// with `-`, or a value with NUL or a newline, is refused.
pub fn drain_args(context: &str, node: &str) -> Result<Vec<String>, ExecScriptError> {
    let invalid = |value: &str| value.contains(['\0', '\n']);
    if node.is_empty() || node.starts_with('-') || invalid(node) || invalid(context) {
        return Err(ExecScriptError::InvalidArgument);
    }
    let mut args = vec![
        format!("--context={context}"),
        "drain".to_string(),
        node.to_string(),
    ];
    args.extend(DRAIN_FLAGS.iter().map(|flag| (*flag).to_string()));
    Ok(args)
}

/// The command line to copy when no terminal can be opened (or kubectl is missing):
/// `KUBECONFIG=<files> kubectl --context=… drain <node> --ignore-daemonsets
/// --delete-emptydir-data`, every value quoted when it needs it.
pub fn drain_copy_line(
    kubeconfig: &[PathBuf],
    context: &str,
    node: &str,
) -> Result<String, ExecScriptError> {
    let args = drain_args(context, node)?;
    let mut line = String::new();
    if let Some(list) = kubeconfig_value(kubeconfig) {
        let list = String::from_utf8_lossy(&os_bytes(&list)).into_owned();
        line.push_str("KUBECONFIG=");
        line.push_str(&sh_word(&list)?);
        line.push(' ');
    }
    line.push_str("kubectl ");
    line.push_str(&quoted_line(&args)?);
    Ok(line)
}

/// The drain script of `plan` (a POSIX `sh` script, as bytes: paths may hold any byte).
pub fn drain_script(
    plan: &DrainPlan,
    texts: &DrainScriptTexts,
) -> Result<Vec<u8>, ExecScriptError> {
    let args = drain_args(&plan.context, &plan.node)?;
    let mut out = Script::default();
    out.line(b"#!/bin/sh");
    out.line(b"# Kubetaro drain script: written for one terminal, deleted after use.");
    out.assign("kd_script", &os_bytes(plan.script_path.as_os_str()))?;
    match plan.delete_at {
        DeleteAt::Launch => out.line(b"rm -f -- \"$kd_script\""),
        DeleteAt::Exit => out.line(b"trap 'rm -f -- \"$kd_script\"' EXIT"),
    }
    out.line(b"trap 'exit 129' HUP");
    out.line(b"trap 'exit 130' INT");
    out.line(b"trap 'exit 143' TERM");
    out.environment(
        &plan.env_changes,
        plan.path.as_ref(),
        &plan.kubeconfig,
        &plan.identity,
    )?;
    out.print_line(&texts.header)?;
    let mut command = sh_quote(&os_bytes(plan.kubectl.as_os_str()))?;
    for arg in args {
        command.push(b' ');
        command.extend(sh_quote(arg.as_bytes())?);
    }
    out.line(&command);
    out.line(b"kd_status=$?");
    out.raw(b"printf '%s ' ");
    out.line(&sh_quote(texts.press_enter.as_bytes())?);
    out.line(b"read kd_answer");
    out.line(b"exit \"$kd_status\"");
    Ok(out.bytes)
}
