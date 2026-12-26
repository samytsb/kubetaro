//! The exec script: what runs in the system terminal for "exec".
//!
//! The host writes [`script`] into a temporary file (mode 0700, created with
//! `O_EXCL`) and opens a terminal on it. The script:
//!
//! 1. deletes itself: at launch on macOS, at its exit on Linux ([`DeleteAt`]);
//! 2. restores the environment from before AppRun (an AppImage changes
//!    `LD_LIBRARY_PATH` and friends for the app, never for the child processes,
//!    [`pre_apprun_changes`]);
//! 3. exports `PATH` (the resolved one), `KUBECONFIG` (the list the app loaded) and the
//!    identity variables ([`EXEC_IDENTITY_ENV_VARS`]);
//! 4. runs `<absolute kubectl> --context=<ctx> --namespace=<ns> exec -it <pod> -c
//!    <container> -- <shell>` (or the `kubectl debug` template of the settings), its
//!    standard error shown live and kept for step 5;
//! 5. on exit code 126 or 127, or when kubectl said "executable file not found", prints
//!    the "pas de shell dans ce conteneur ?" hint with the `kubectl debug` command
//!    ([`debug_command_line`]) and waits for Enter.
//!
//! Every value is quoted for a POSIX shell in single quotes ([`sh_quote`]): any byte is
//! kept as is, except NUL and newline, which are refused
//! ([`ExecScriptError::InvalidArgument`], `exec.invalid_argument`). The options are
//! written `--context=` and `--namespace=`, so that a value can never be read as
//! another option. No secret goes into the script: the identity variables name a
//! profile, a region or a folder, never a token.
//!
//! The login script of "Lancer dans un terminal" ([`login_script`]) is written the same
//! way, with the `PATH` of exec plugins and the login command only. So is the drain
//! script of "Drainer…" ([`drain_script`]): the same environment as an exec, then
//! `kubectl --context=<ctx> drain <node> --ignore-daemonsets --delete-emptydir-data`
//! ([`drain_args`]), then it waits for Enter.
//!
//! Depends only on [`crate::live`] (the resolved environment) and `kd-api`.

mod drain;
mod login;

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use kd_api::Code;
use thiserror::Error;

use crate::live::{IDENTITY_ENV_VARS, ResolvedEnv};

pub use self::drain::{DrainPlan, DrainScriptTexts, drain_args, drain_copy_line, drain_script};
pub use self::login::{LoginPlan, LoginScriptTexts, login_script};

/// The variables of the resolved environment the script exports besides `PATH` and
/// `KUBECONFIG`: those that choose the identity of an exec plugin
/// ([`IDENTITY_ENV_VARS`]) and the configuration files of the cloud CLIs. Never a
/// token or a key.
pub const EXEC_IDENTITY_ENV_VARS: [&str; 10] = [
    IDENTITY_ENV_VARS[0],
    IDENTITY_ENV_VARS[1],
    IDENTITY_ENV_VARS[2],
    IDENTITY_ENV_VARS[3],
    "AWS_DEFAULT_REGION",
    "AWS_CONFIG_FILE",
    "AWS_SHARED_CREDENTIALS_FILE",
    "CLOUDSDK_CONFIG",
    "CLOUDSDK_CORE_PROJECT",
    "KUBECACHEDIR",
];

/// The variables an AppRun script may change for the app: they are given back their
/// value from before AppRun in every child process.
pub const APPRUN_ENV_VARS: [&str; 12] = [
    "LD_LIBRARY_PATH",
    "LD_PRELOAD",
    "PATH",
    "PYTHONPATH",
    "PYTHONHOME",
    "PERLLIB",
    "PERL5LIB",
    "XDG_DATA_DIRS",
    "GSETTINGS_SCHEMA_DIR",
    "GDK_PIXBUF_MODULE_FILE",
    "GIO_MODULE_DIR",
    "QT_PLUGIN_PATH",
];

/// The variables AppImage sets for the app only; child processes never get them.
pub const APPIMAGE_ONLY_VARS: [&str; 4] = ["APPDIR", "APPIMAGE", "ARGV0", "OWD"];

/// Prefix of the variables in which the AppRun of the app saves the value it replaced
/// (`KD_APPRUN_ORIG_LD_LIBRARY_PATH`); an empty saved value means "was not set".
pub const APPRUN_SAVED_PREFIX: &str = "KD_APPRUN_ORIG_";

/// The image of the default `kubectl debug` command.
pub const DEBUG_IMAGE: &str = kd_api::debug_shell::DEFAULT_IMAGE;

/// The message of kubectl when the shell does not exist in the container.
pub const NOT_FOUND_MESSAGE: &str = "executable file not found";

/// Why a script cannot be built.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ExecScriptError {
    /// A value holds NUL or a newline, or the path of a kubeconfig file holds the separator of
    /// the lists of paths (`exec.invalid_argument`).
    #[error("a value of the exec command holds NUL, a newline or the separator of a list")]
    InvalidArgument,
    /// The `kubectl debug` template of the settings does not start with `kubectl`
    /// (`exec.invalid_argument`).
    #[error("the kubectl debug template does not start with kubectl")]
    InvalidTemplate,
}

impl ExecScriptError {
    /// The code the UI renders.
    pub fn code(self) -> Code {
        Code::ExecInvalidArgument
    }
}

/// One change of the environment of a child process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnvChange {
    /// Set the variable.
    Set(String, String),
    /// Remove the variable.
    Unset(String),
}

/// The container to open a shell in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecTarget {
    /// The context name (`--context=`).
    pub context: String,
    /// The namespace (`--namespace=`).
    pub namespace: String,
    /// The Pod.
    pub pod: String,
    /// The container (`-c`).
    pub container: String,
}

/// What runs in the container.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExecProgram {
    /// `kubectl exec -it … -- <shell>` (`sh` or `bash`).
    Shell(String),
    /// `kubectl debug`: the template of the settings (words separated by spaces, with
    /// `{pod}`, `{container}`, `{namespace}` and `{context}`), or the default command
    /// ([`debug_argv`]) without one.
    KubectlDebug(Option<String>),
}

/// When the script deletes itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeleteAt {
    /// As its first command (macOS: Terminal has opened the file).
    Launch,
    /// When it exits (Linux).
    Exit,
}

/// Everything the script needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecPlan {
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
    /// The container.
    pub target: ExecTarget,
    /// What runs in it.
    pub program: ExecProgram,
    /// Where the script lives (it deletes this path).
    pub script_path: PathBuf,
    /// When it deletes itself.
    pub delete_at: DeleteAt,
}

/// The lines the script prints, from the catalog of the UI (kd-catalog).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ScriptTexts {
    /// The first line.
    pub header: String,
    /// The hint on exit 126 or 127, or "executable file not found".
    pub no_shell_hint: String,
    /// The prompt before the script waits for Enter.
    pub press_enter: String,
}

/// `value` as one POSIX shell word in single quotes: every byte is kept as is (inside
/// single quotes only `'` is special, written `'\''`). NUL and newline are refused.
pub fn sh_quote(value: &[u8]) -> Result<Vec<u8>, ExecScriptError> {
    if value.iter().any(|byte| *byte == 0 || *byte == b'\n') {
        return Err(ExecScriptError::InvalidArgument);
    }
    let mut quoted = Vec::with_capacity(value.len() + 2);
    quoted.push(b'\'');
    for byte in value {
        if *byte == b'\'' {
            quoted.extend_from_slice(br"'\''");
        } else {
            quoted.push(*byte);
        }
    }
    quoted.push(b'\'');
    Ok(quoted)
}

/// [`sh_quote`] of a text, as text.
pub fn sh_quote_str(value: &str) -> Result<String, ExecScriptError> {
    let quoted = sh_quote(value.as_bytes())?;
    // Quoting only adds ASCII quotes and backslashes around UTF-8 text.
    String::from_utf8(quoted).map_err(|_| ExecScriptError::InvalidArgument)
}

/// `value` as one shell word for a command line the user reads: as it is when it only
/// holds safe characters (letters, digits, `-_.:/@,+=%`), else [`sh_quote_str`]. NUL
/// and newline are refused.
pub fn sh_word(value: &str) -> Result<String, ExecScriptError> {
    let safe = !value.is_empty()
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.:/@,+=%".contains(c));
    if safe {
        Ok(value.to_string())
    } else {
        sh_quote_str(value)
    }
}

/// The bytes of an OS string (any byte on Unix; elsewhere its UTF-8 form).
pub fn os_bytes(value: &OsStr) -> Vec<u8> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        value.as_bytes().to_vec()
    }
    #[cfg(not(unix))]
    {
        value.to_string_lossy().into_owned().into_bytes()
    }
}

/// The arguments of kubectl (without the program) for `plan`.
pub fn kubectl_args(
    target: &ExecTarget,
    program: &ExecProgram,
) -> Result<Vec<String>, ExecScriptError> {
    match program {
        ExecProgram::Shell(shell) => Ok(vec![
            format!("--context={}", target.context),
            format!("--namespace={}", target.namespace),
            "exec".to_string(),
            "-it".to_string(),
            target.pod.clone(),
            "-c".to_string(),
            target.container.clone(),
            "--".to_string(),
            shell.clone(),
        ]),
        ExecProgram::KubectlDebug(None) => Ok(debug_argv(target)),
        ExecProgram::KubectlDebug(Some(template)) => expand_debug_template(template, target),
    }
}

/// The arguments of the default `kubectl debug` command: `--context=<ctx>
/// --namespace=<ns> debug -it <pod> --image=busybox:1.36 --target=<container>`.
pub fn debug_argv(target: &ExecTarget) -> Vec<String> {
    vec![
        format!("--context={}", target.context),
        format!("--namespace={}", target.namespace),
        "debug".to_string(),
        "-it".to_string(),
        target.pod.clone(),
        format!("--image={DEBUG_IMAGE}"),
        format!("--target={}", target.container),
    ]
}

/// The arguments of a `kubectl debug` template of the settings: its words after
/// `kubectl`, with `{pod}`, `{container}`, `{namespace}` and `{context}` filled, and
/// `--context=` and `--namespace=` put first when the template does not set them.
pub fn expand_debug_template(
    template: &str,
    target: &ExecTarget,
) -> Result<Vec<String>, ExecScriptError> {
    let mut words = template.split_ascii_whitespace();
    if words.next() != Some("kubectl") {
        return Err(ExecScriptError::InvalidTemplate);
    }
    let filled: Vec<String> = words
        .map(|word| {
            word.replace("{pod}", &target.pod)
                .replace("{container}", &target.container)
                .replace("{namespace}", &target.namespace)
                .replace("{context}", &target.context)
        })
        .collect();
    let sets = |option: &str| {
        filled
            .iter()
            .any(|word| word == option || word.starts_with(&format!("{option}=")))
    };
    let mut args = Vec::new();
    if !sets("--context") {
        args.push(format!("--context={}", target.context));
    }
    if !sets("--namespace") && !sets("-n") {
        args.push(format!("--namespace={}", target.namespace));
    }
    args.extend(filled);
    Ok(args)
}

/// The command line of `words`, each word quoted when it needs it ([`sh_word`]).
fn quoted_line(words: &[String]) -> Result<String, ExecScriptError> {
    let quoted: Result<Vec<String>, ExecScriptError> =
        words.iter().map(|word| sh_word(word)).collect();
    Ok(quoted?.join(" "))
}

/// The `kubectl debug -it <pod> --image=busybox:1.36 --target=<container>
/// --namespace=<ns> --context=<ctx>` line of the "pas de shell ?" hint,
/// with `kubectl` as is and every value quoted when it needs it.
pub fn debug_command_line(target: &ExecTarget) -> Result<String, ExecScriptError> {
    let words = [
        "debug".to_string(),
        "-it".to_string(),
        target.pod.clone(),
        format!("--image={DEBUG_IMAGE}"),
        format!("--target={}", target.container),
        format!("--namespace={}", target.namespace),
        format!("--context={}", target.context),
    ];
    Ok(format!("kubectl {}", quoted_line(&words)?))
}

/// The command line to copy when no terminal can be opened (or kubectl is missing):
/// `KUBECONFIG=<files> kubectl --context=… --namespace=… exec -it …`, every value quoted
/// when it needs it, or its PowerShell form on Windows. `kubectl` stays bare: the user runs
/// it in their own terminal.
pub fn copy_command_line(
    kubeconfig: &[PathBuf],
    target: &ExecTarget,
    program: &ExecProgram,
) -> Result<String, ExecScriptError> {
    let args = kubectl_args(target, program)?;
    copied_line(kubeconfig, &args, cfg!(windows))
}

/// The line to copy that runs kubectl with `args` on the files of the app: for a POSIX
/// shell, or for PowerShell, the terminal of Windows
/// (`$env:KUBECONFIG = '<files>'; kubectl …`).
fn copied_line(
    kubeconfig: &[PathBuf],
    args: &[String],
    powershell: bool,
) -> Result<String, ExecScriptError> {
    let list = kubeconfig_value(kubeconfig)?
        .map(|list| String::from_utf8_lossy(&os_bytes(&list)).into_owned());
    if !powershell {
        let files = match list {
            Some(list) => format!("KUBECONFIG={} ", sh_word(&list)?),
            None => String::new(),
        };
        return Ok(format!("{files}kubectl {}", quoted_line(args)?));
    }
    let files = match list {
        Some(list) => format!("$env:KUBECONFIG = {}; ", powershell_quote(&list)?),
        None => String::new(),
    };
    let words: Result<Vec<String>, ExecScriptError> =
        args.iter().map(|word| powershell_word(word)).collect();
    Ok(format!("{files}kubectl {}", words?.join(" ")))
}

/// `value` as one word of a PowerShell line: as it is when it only holds characters
/// PowerShell reads as text anywhere in a word, else [`powershell_quote`].
fn powershell_word(value: &str) -> Result<String, ExecScriptError> {
    let safe = !value.is_empty()
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.:/=".contains(c));
    if safe {
        Ok(value.to_string())
    } else {
        powershell_quote(value)
    }
}

/// `value` between the single quotes of PowerShell, where only a quote is special: `'` or a
/// typographic one, written twice. NUL and line breaks are refused, as in [`sh_quote`].
fn powershell_quote(value: &str) -> Result<String, ExecScriptError> {
    if value.contains(['\0', '\n', '\r']) {
        return Err(ExecScriptError::InvalidArgument);
    }
    let mut quoted = String::from("'");
    for c in value.chars() {
        if matches!(c, '\'' | '\u{2018}'..='\u{201B}') {
            quoted.push(c);
        }
        quoted.push(c);
    }
    quoted.push('\'');
    Ok(quoted)
}

/// The `KUBECONFIG` value of a file list (joined like `PATH`); `None` for an empty list. A
/// path that holds a `:` is refused (Windows has a quote for its `;`): without the variable,
/// kubectl and helm would read `~/.kube/config`, which may lead to another cluster.
pub fn kubeconfig_value(files: &[PathBuf]) -> Result<Option<OsString>, ExecScriptError> {
    if files.is_empty() {
        return Ok(None);
    }
    std::env::join_paths(files)
        .map(Some)
        .map_err(|_| ExecScriptError::InvalidArgument)
}

/// The identity variables of `env` that are set ([`EXEC_IDENTITY_ENV_VARS`]).
pub fn identity_vars(env: &ResolvedEnv) -> Vec<(String, String)> {
    EXEC_IDENTITY_ENV_VARS
        .iter()
        .filter_map(|name| {
            env.expose(name)
                .map(|value| ((*name).to_string(), value.to_string()))
        })
        .collect()
}

/// The changes that give the child processes the environment from before AppRun,
/// read from `lookup` (the resolved environment). Nothing when the app does not
/// run from an AppImage (no `APPDIR`).
///
/// For each variable of [`APPRUN_ENV_VARS`]: the value AppRun saved in
/// `KD_APPRUN_ORIG_<NAME>` when there is one (empty: the variable was not set);
/// otherwise, for a list of paths, the entries inside `APPDIR` are removed (an empty
/// list unsets it). The variables of [`APPIMAGE_ONLY_VARS`] and the saved values are
/// unset.
pub fn pre_apprun_changes(lookup: &dyn Fn(&str) -> Option<String>) -> Vec<EnvChange> {
    let Some(app_dir) = lookup("APPDIR").filter(|dir| !dir.is_empty()) else {
        return Vec::new();
    };
    let app_dir = PathBuf::from(app_dir);
    let mut changes = Vec::new();
    for name in APPRUN_ENV_VARS {
        let saved_name = format!("{APPRUN_SAVED_PREFIX}{name}");
        if let Some(saved) = lookup(&saved_name) {
            changes.push(if saved.is_empty() {
                EnvChange::Unset(name.to_string())
            } else {
                EnvChange::Set(name.to_string(), saved)
            });
            changes.push(EnvChange::Unset(saved_name));
            continue;
        }
        let Some(current) = lookup(name) else {
            continue;
        };
        let kept: Vec<PathBuf> = std::env::split_paths(&current)
            .filter(|entry| !entry.as_os_str().is_empty() && !entry.starts_with(&app_dir))
            .collect();
        let joined = std::env::join_paths(&kept)
            .ok()
            .map(|value| value.to_string_lossy().into_owned())
            .unwrap_or_default();
        if joined == current {
            continue;
        }
        changes.push(if joined.is_empty() {
            EnvChange::Unset(name.to_string())
        } else {
            EnvChange::Set(name.to_string(), joined)
        });
    }
    for name in APPIMAGE_ONLY_VARS {
        if lookup(name).is_some() {
            changes.push(EnvChange::Unset(name.to_string()));
        }
    }
    changes
}

/// The script of `plan` (a POSIX `sh` script, as bytes: paths may hold any byte).
pub fn script(plan: &ExecPlan, texts: &ScriptTexts) -> Result<Vec<u8>, ExecScriptError> {
    let mut out = Script::default();
    out.line(b"#!/bin/sh");
    out.line(b"# Kubetaro exec script: written for one terminal, deleted after use.");
    out.assign("kd_script", &os_bytes(plan.script_path.as_os_str()))?;
    out.line(b"kd_log=");
    out.line(b"kd_cleanup() { [ -n \"$kd_log\" ] && rm -f -- \"$kd_log\"; }");
    match plan.delete_at {
        DeleteAt::Launch => {
            out.line(b"rm -f -- \"$kd_script\"");
            out.line(b"trap 'kd_cleanup' EXIT");
        }
        DeleteAt::Exit => {
            out.line(b"trap 'kd_cleanup; rm -f -- \"$kd_script\"' EXIT");
        }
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
    // kubectl, its standard error shown live and kept in a file for the hint.
    let mut command = sh_quote(&os_bytes(plan.kubectl.as_os_str()))?;
    for arg in kubectl_args(&plan.target, &plan.program)? {
        command.push(b' ');
        command.extend(sh_quote(arg.as_bytes())?);
    }
    let log_template = plan
        .script_path
        .parent()
        .unwrap_or(Path::new("/tmp"))
        .join("kd-exec-log.XXXXXX");
    out.raw(b"kd_log=$(mktemp ");
    out.raw(&sh_quote(&os_bytes(log_template.as_os_str()))?);
    out.line(b" 2>/dev/null) || kd_log=");
    out.line(b"if [ -n \"$kd_log\" ]; then");
    out.line(b"  exec 3>&1");
    out.raw(b"  kd_status=$( { { ");
    out.raw(&command);
    out.line(b" 2>&1 1>&3 3>&- 4>&-; echo \"$?\" >&4; } | tee \"$kd_log\" >&2 3>&- 4>&-; } 4>&1 )");
    out.line(b"  exec 3>&-");
    out.line(b"else");
    out.raw(b"  ");
    out.line(&command);
    out.line(b"  kd_status=$?");
    out.line(b"fi");
    out.line(b"kd_hint=no");
    out.line(b"case \"$kd_status\" in 126|127) kd_hint=yes ;; esac");
    out.raw(b"if [ -n \"$kd_log\" ] && grep -q ");
    out.raw(&sh_quote(NOT_FOUND_MESSAGE.as_bytes())?);
    out.line(b" \"$kd_log\" 2>/dev/null; then kd_hint=yes; fi");
    out.line(b"if [ \"$kd_hint\" = yes ]; then");
    out.raw(b"  ");
    out.print_line(&texts.no_shell_hint)?;
    out.raw(b"  printf '%s ' ");
    out.line(&sh_quote(texts.press_enter.as_bytes())?);
    out.line(b"  read kd_answer");
    out.line(b"fi");
    out.line(b"exit \"${kd_status:-1}\"");
    Ok(out.bytes)
}

/// A variable name the script may write: letters, digits and `_`, not starting with a
/// digit.
fn check_name(name: &str) -> Result<(), ExecScriptError> {
    let valid = !name.is_empty()
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if valid {
        Ok(())
    } else {
        Err(ExecScriptError::InvalidArgument)
    }
}

/// The bytes of a script, line by line.
#[derive(Default)]
struct Script {
    bytes: Vec<u8>,
}

impl Script {
    fn raw(&mut self, text: &[u8]) {
        self.bytes.extend_from_slice(text);
    }

    fn line(&mut self, text: &[u8]) {
        self.raw(text);
        self.bytes.push(b'\n');
    }

    /// `name='value'`.
    fn assign(&mut self, name: &str, value: &[u8]) -> Result<(), ExecScriptError> {
        check_name(name)?;
        self.raw(name.as_bytes());
        self.raw(b"=");
        let quoted = sh_quote(value)?;
        self.line(&quoted);
        Ok(())
    }

    /// `export name='value'`.
    fn export(&mut self, name: &str, value: &[u8]) -> Result<(), ExecScriptError> {
        self.raw(b"export ");
        self.assign(name, value)
    }

    /// The environment from before AppRun (`env_changes`), then what kubectl needs:
    /// `PATH`, `KUBECONFIG` (unset without files) and the identity variables.
    fn environment(
        &mut self,
        env_changes: &[EnvChange],
        path: Option<&OsString>,
        kubeconfig: &[PathBuf],
        identity: &[(String, String)],
    ) -> Result<(), ExecScriptError> {
        for change in env_changes {
            match change {
                EnvChange::Set(name, value) => self.export(name, value.as_bytes())?,
                EnvChange::Unset(name) => {
                    check_name(name)?;
                    self.raw(b"unset ");
                    self.line(name.as_bytes());
                }
            }
        }
        if let Some(path) = path {
            self.export("PATH", &os_bytes(path))?;
        }
        match kubeconfig_value(kubeconfig)? {
            Some(list) => self.export("KUBECONFIG", &os_bytes(&list))?,
            None => self.line(b"unset KUBECONFIG"),
        }
        for (name, value) in identity {
            self.export(name, value.as_bytes())?;
        }
        Ok(())
    }

    /// `printf '%s\n' 'text'`.
    fn print_line(&mut self, text: &str) -> Result<(), ExecScriptError> {
        self.raw(b"printf '%s\\n' ");
        let quoted = sh_quote(text.as_bytes())?;
        self.line(&quoted);
        Ok(())
    }
}

// Scripts of a POSIX shell on paths of Unix: Windows writes none.
#[cfg(all(test, unix))]
mod tests;
