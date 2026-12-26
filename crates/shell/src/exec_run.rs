//! One exec of the live host: kubectl found on the resolved PATH, the script written with
//! `O_EXCL` and mode 0700, a terminal opened through the [`TerminalLauncher`], the
//! clipboard as the fallback. Private: it uses kd-core (`exec_script`, `auth`).
//!
//! "Lancer dans un terminal" of the connection banner ([`run_login`]) goes the same
//! way with the login script: the `PATH` of exec plugins and the login command of
//! aws, gcloud or az, nothing else. So does "Drainer…" of a Node ([`run_drain`]): the
//! environment of an exec, then `kubectl --context=<ctx> drain <node>
//! --ignore-daemonsets --delete-emptydir-data`.
//!
//! Where the script goes: `$TMPDIR` on macOS (`<name>.command`, deleted by itself at
//! launch), `$XDG_RUNTIME_DIR` on Linux (deleted by itself after use), both read from
//! the resolved environment; without them, a private folder of the app (mode 0700).
//! A script whose terminal did not start is deleted at once. Windows has no script: the
//! terminal runs the command itself, with `KUBECONFIG` and `PATH` in its environment.

use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use kd_api::codes::param;
use kd_api::connection::LoginTerminalOutcome;
use kd_api::protected::ExecShellChoice;
use kd_api::text::display_safe;
use kd_api::{Code, ObjectKey, Params};
use kd_catalog::Locale;
use kd_core::auth::{LoginCommand, plugin_path_value, resolve_program};
use kd_core::exec_script::{
    DeleteAt, DrainPlan, DrainScriptTexts, EnvChange, ExecPlan, ExecProgram, ExecScriptError,
    ExecTarget, LoginPlan, LoginScriptTexts, ScriptTexts, copy_command_line, debug_command_line,
    drain_args, drain_copy_line, drain_script, identity_vars, kubeconfig_value, kubectl_args,
    login_script, pre_apprun_changes, script,
};
use kd_core::helm::Helm;
use kd_core::live::ResolvedEnv;
use kd_core::port_forward::ForwardCommand;

use crate::settings::{ExecShell, Platform, Settings};
use crate::terminal::{
    LaunchCommand, LaunchResult, LaunchTarget, TerminalLauncher, terminal_candidates,
};

/// Everything an exec needs besides its target.
#[derive(Clone)]
pub(crate) struct ExecEnvironment {
    /// The resolved environment (login shell).
    pub(crate) env: ResolvedEnv,
    /// How its `PATH` was read (`zsh -il (0.4 s)`), for `exec.kubectl_not_found`.
    pub(crate) path_source: Option<String>,
    /// The kubeconfig files the app loaded, in merge order.
    pub(crate) kubeconfig: Vec<PathBuf>,
    /// The context.
    pub(crate) context: String,
    /// The settings (shell, terminal template, extra PATH).
    pub(crate) settings: Settings,
    /// The platform rules.
    pub(crate) platform: Platform,
    /// The script folder of the configuration, if forced.
    pub(crate) script_dir: Option<PathBuf>,
    /// The private folder used without `$TMPDIR` or `$XDG_RUNTIME_DIR`.
    pub(crate) fallback_dir: PathBuf,
}

/// What an exec gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ExecOutcome {
    /// A terminal opened.
    Launched {
        /// Which one.
        terminal: String,
    },
    /// No terminal opened: the command for the clipboard.
    Copied {
        /// The command line.
        command: String,
        /// The host put it on the clipboard.
        copied: bool,
        /// Why (`exec.terminal_not_found`, `exec.launch_failed`).
        code: Code,
    },
    /// The exec cannot be built.
    Unavailable {
        /// `exec.kubectl_not_found`, `exec.invalid_argument`.
        code: Code,
        /// Its parameters.
        params: Params,
    },
    /// The script could not be written.
    Failed {
        /// `exec.script_failed`.
        code: Code,
        /// Its parameters.
        params: Params,
    },
}

/// The name of kubectl on `platform`.
fn kubectl_name(platform: Platform) -> &'static str {
    match platform {
        Platform::Windows => "kubectl.exe",
        Platform::MacOs | Platform::Linux => "kubectl",
    }
}

/// kubectl on the resolved PATH (and the extra folders of the settings).
pub(crate) fn find_kubectl(
    env: &ResolvedEnv,
    settings: &Settings,
    platform: Platform,
) -> Option<PathBuf> {
    resolve_program(kubectl_name(platform), env, &settings.extra_path)
}

/// What runs in the container for `choice`, with the settings.
pub(crate) fn program_for(choice: ExecShellChoice, settings: &Settings) -> ExecProgram {
    let from_settings = || match &settings.exec_shell {
        ExecShell::Sh => ExecProgram::Shell("sh".to_string()),
        ExecShell::Bash => ExecProgram::Shell("bash".to_string()),
        ExecShell::KubectlDebug(template) => ExecProgram::KubectlDebug(Some(template.clone())),
    };
    match choice {
        ExecShellChoice::Settings => from_settings(),
        ExecShellChoice::Sh => ExecProgram::Shell("sh".to_string()),
        ExecShellChoice::Bash => ExecProgram::Shell("bash".to_string()),
        ExecShellChoice::KubectlDebug | ExecShellChoice::DebugRestricted => match &settings
            .exec_shell
        {
            ExecShell::KubectlDebug(template) => ExecProgram::KubectlDebug(Some(template.clone())),
            ExecShell::Sh | ExecShell::Bash => ExecProgram::KubectlDebug(None),
        },
    }
}

/// The exec target of a Pod and a container; `None` when a value could be read as an
/// option (it starts with `-`) or is empty.
pub(crate) fn target_for(context: &str, pod: &ObjectKey, container: &str) -> Option<ExecTarget> {
    let namespace = pod.namespace.clone()?;
    let values = [context, namespace.as_str(), pod.name.as_str(), container];
    if values
        .iter()
        .any(|value| value.is_empty() || value.starts_with('-'))
    {
        return None;
    }
    Some(ExecTarget {
        context: context.to_string(),
        namespace,
        pod: pod.name.clone(),
        container: container.to_string(),
    })
}

/// Whether a kubectl argument may go on a Windows command line: ASCII letters and
/// digits and `- _ . : @ / = + ,` only (enough for EKS ARNs, GKE and eksctl context
/// names and every Kubernetes name). Quotes, `;`, `` ` ``, `$`, spaces and anything
/// else are refused with `exec.invalid_argument`.
pub(crate) fn windows_safe(word: &str) -> bool {
    !word.is_empty()
        && word
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || "-_.:@/=+,".contains(character))
}

/// The parameters of `exec.kubectl_not_found`: the command to copy and how the PATH
/// was read.
pub(crate) fn kubectl_missing_params(
    kubeconfig: &[PathBuf],
    path_source: Option<&str>,
    target: &ExecTarget,
    program: &ExecProgram,
) -> Params {
    let mut params = Params::new();
    if let Ok(command) = copy_command_line(kubeconfig, target, program) {
        params.insert(param::COMMAND.to_string(), command);
    }
    if let Some(source) = path_source {
        params.insert(param::PATH.to_string(), source.to_string());
    }
    params
}

/// Runs one exec: builds the script, opens a terminal, or copies the command. The
/// lines the script prints are in `language`, the language of the UI that asked.
pub(crate) fn run_exec(
    environment: &ExecEnvironment,
    pod: &ObjectKey,
    container: &str,
    choice: ExecShellChoice,
    language: Locale,
    launcher: &dyn TerminalLauncher,
) -> ExecOutcome {
    let invalid = || ExecOutcome::Unavailable {
        code: Code::ExecInvalidArgument,
        params: Params::new(),
    };
    let Some(target) = target_for(&environment.context, pod, container) else {
        return invalid();
    };
    let program = program_for(choice, &environment.settings);
    let Ok(command_line) = copy_command_line(&environment.kubeconfig, &target, &program) else {
        return invalid();
    };
    let changes =
        pre_apprun_changes(&|name: &str| environment.env.expose(name).map(str::to_string));
    let restored = restored_env(&environment.env, &changes);
    let Some(kubectl) = find_kubectl(&restored, &environment.settings, environment.platform) else {
        return ExecOutcome::Unavailable {
            code: Code::ExecKubectlNotFound,
            params: kubectl_missing_params(
                &environment.kubeconfig,
                environment.path_source.as_deref(),
                &target,
                &program,
            ),
        };
    };
    let path = plugin_path_value(&restored, &environment.settings.extra_path);
    let lookup_env = |name: &str| restored.expose(name).map(str::to_string);
    let find = |name: &str| resolve_program(name, &restored, &environment.settings.extra_path);

    if environment.platform == Platform::Windows {
        let Ok(args) = kubectl_args(&target, &program) else {
            return invalid();
        };
        // No script on Windows: the words go through `wt.exe` or PowerShell, so they
        // keep to characters neither can read as syntax.
        if !args.iter().all(|word| windows_safe(word)) {
            return invalid();
        }
        let mut argv: Vec<OsString> = vec![kubectl.into_os_string()];
        argv.extend(args.into_iter().map(OsString::from));
        let candidates = terminal_candidates(
            environment.platform,
            LaunchTarget::Argv(&argv),
            None,
            &lookup_env,
            &find,
        );
        let changes = kubectl_changes(changes, &environment.kubeconfig, path.as_deref());
        return launch_first(
            Purpose::Exec,
            candidates,
            &changes,
            &command_line,
            launcher,
            None,
        );
    }

    let place = ScriptPlace::of(environment, &restored);
    let folder = place.folder.clone();
    let failed = |folder: &Path| ExecOutcome::Failed {
        code: Code::ExecScriptFailed,
        params: script_failed_params(folder),
    };
    let Ok(debug_line) = debug_command_line(&target) else {
        return invalid();
    };
    let texts = script_texts(language, &target, &debug_line);
    let Ok((script_path, mut file)) = create_script_file(&folder, "kd-exec", place.suffix) else {
        return failed(&folder);
    };
    let plan = ExecPlan {
        kubectl,
        kubeconfig: environment.kubeconfig.clone(),
        path,
        identity: identity_vars(&restored),
        env_changes: changes.clone(),
        target,
        program,
        script_path: script_path.clone(),
        delete_at: place.delete_at,
    };
    let bytes = match script(&plan, &texts) {
        Ok(bytes) => bytes,
        Err(ExecScriptError::InvalidArgument | ExecScriptError::InvalidTemplate) => {
            drop(file);
            let _ = std::fs::remove_file(&script_path);
            return invalid();
        }
    };
    let written = file.write_all(&bytes).and_then(|()| file.sync_all());
    drop(file);
    if written.is_err() {
        let _ = std::fs::remove_file(&script_path);
        return failed(&folder);
    }
    let candidates = terminal_candidates(
        environment.platform,
        LaunchTarget::Script(&script_path),
        environment.settings.terminal_command.as_deref(),
        &lookup_env,
        &find,
    );
    launch_first(
        Purpose::Exec,
        candidates,
        &changes,
        &command_line,
        launcher,
        Some(&script_path),
    )
}

/// The parameters of `exec.kubectl_not_found` for the drain of `node`: the command to
/// copy and how the PATH was read.
pub(crate) fn drain_missing_params(
    kubeconfig: &[PathBuf],
    path_source: Option<&str>,
    context: &str,
    node: &str,
) -> Params {
    let mut params = Params::new();
    if let Ok(command) = drain_copy_line(kubeconfig, context, node) {
        params.insert(param::COMMAND.to_string(), command);
    }
    if let Some(source) = path_source {
        params.insert(param::PATH.to_string(), source.to_string());
    }
    params
}

/// "Drainer…" of `node`: the drain script in a terminal, exactly as an exec (the same
/// environment, the same context and kubeconfig files), or its command on the
/// clipboard. The app sends nothing to the cluster: kubectl does the drain. The lines
/// the script prints are in `language`, the language of the UI that asked.
///
/// One log line names the drain: `action = "drain"`, the context and the Node
/// (display-safe), the outcome (`launched`, `copied`, `not_copied` or `refused`) and
/// its code. Never the script, the command or the kubeconfig files.
pub(crate) fn run_drain(
    environment: &ExecEnvironment,
    node: &ObjectKey,
    language: Locale,
    launcher: &dyn TerminalLauncher,
) -> ExecOutcome {
    let outcome = drain_in_terminal(environment, node, language, launcher);
    let (result, code) = match &outcome {
        ExecOutcome::Launched { .. } => ("launched", None),
        ExecOutcome::Copied { copied, code, .. } => {
            (if *copied { "copied" } else { "not_copied" }, Some(*code))
        }
        ExecOutcome::Unavailable { code, .. } | ExecOutcome::Failed { code, .. } => {
            ("refused", Some(*code))
        }
    };
    tracing::info!(
        action = "drain",
        context = %display_safe(&environment.context),
        node = %display_safe(&node.name),
        outcome = result,
        code = code.map(Code::as_str),
        "drain answered"
    );
    outcome
}

/// [`run_drain`] without its log line.
fn drain_in_terminal(
    environment: &ExecEnvironment,
    node: &ObjectKey,
    language: Locale,
    launcher: &dyn TerminalLauncher,
) -> ExecOutcome {
    let invalid = || ExecOutcome::Unavailable {
        code: Code::ExecInvalidArgument,
        params: Params::new(),
    };
    let context = environment.context.as_str();
    if node.namespace.is_some() || context.is_empty() || context.starts_with('-') {
        return invalid();
    }
    let Ok(command_line) = drain_copy_line(&environment.kubeconfig, context, &node.name) else {
        return invalid();
    };
    let changes =
        pre_apprun_changes(&|name: &str| environment.env.expose(name).map(str::to_string));
    let restored = restored_env(&environment.env, &changes);
    let Some(kubectl) = find_kubectl(&restored, &environment.settings, environment.platform) else {
        return ExecOutcome::Unavailable {
            code: Code::ExecKubectlNotFound,
            params: drain_missing_params(
                &environment.kubeconfig,
                environment.path_source.as_deref(),
                context,
                &node.name,
            ),
        };
    };
    let path = plugin_path_value(&restored, &environment.settings.extra_path);
    let lookup_env = |name: &str| restored.expose(name).map(str::to_string);
    let find = |name: &str| resolve_program(name, &restored, &environment.settings.extra_path);

    if environment.platform == Platform::Windows {
        let Ok(args) = drain_args(context, &node.name) else {
            return invalid();
        };
        // No script on Windows: the words go through `wt.exe` or PowerShell.
        if !args.iter().all(|word| windows_safe(word)) {
            return invalid();
        }
        let mut argv: Vec<OsString> = vec![kubectl.into_os_string()];
        argv.extend(args.into_iter().map(OsString::from));
        let candidates = terminal_candidates(
            environment.platform,
            LaunchTarget::Argv(&argv),
            None,
            &lookup_env,
            &find,
        );
        let changes = kubectl_changes(changes, &environment.kubeconfig, path.as_deref());
        return launch_first(
            Purpose::Drain,
            candidates,
            &changes,
            &command_line,
            launcher,
            None,
        );
    }

    let place = ScriptPlace::of(environment, &restored);
    let folder = place.folder.clone();
    let failed = |folder: &Path| ExecOutcome::Failed {
        code: Code::ExecScriptFailed,
        params: script_failed_params(folder),
    };
    let catalog_texts = kd_catalog::Catalog::new(language).drain_script_texts(&node.name, context);
    let texts = DrainScriptTexts {
        header: catalog_texts.header,
        press_enter: catalog_texts.press_enter,
    };
    let Ok((script_path, mut file)) = create_script_file(&folder, "kd-drain", place.suffix) else {
        return failed(&folder);
    };
    let plan = DrainPlan {
        kubectl,
        kubeconfig: environment.kubeconfig.clone(),
        path,
        identity: identity_vars(&restored),
        env_changes: changes.clone(),
        context: context.to_string(),
        node: node.name.clone(),
        script_path: script_path.clone(),
        delete_at: place.delete_at,
    };
    let bytes = match drain_script(&plan, &texts) {
        Ok(bytes) => bytes,
        Err(ExecScriptError::InvalidArgument | ExecScriptError::InvalidTemplate) => {
            drop(file);
            let _ = std::fs::remove_file(&script_path);
            return invalid();
        }
    };
    let written = file.write_all(&bytes).and_then(|()| file.sync_all());
    drop(file);
    if written.is_err() {
        let _ = std::fs::remove_file(&script_path);
        return failed(&folder);
    }
    let candidates = terminal_candidates(
        environment.platform,
        LaunchTarget::Script(&script_path),
        environment.settings.terminal_command.as_deref(),
        &lookup_env,
        &find,
    );
    launch_first(
        Purpose::Drain,
        candidates,
        &changes,
        &command_line,
        launcher,
        Some(&script_path),
    )
}

/// "Lancer dans un terminal": opens the login `command` of the failure on screen in the
/// system terminal, exactly as an exec opens kubectl. The login script holds the `PATH`
/// of exec plugins (so that the CLI resolves as the plugin did) and the command, nothing
/// else: no token, no plugin argument, no other environment value. When no terminal
/// starts, the script is deleted and the command goes to the clipboard. The lines the
/// script prints are in `language`, the language of the UI that asked.
pub(crate) fn run_login(
    environment: &ExecEnvironment,
    command: &LoginCommand,
    language: Locale,
    launcher: &dyn TerminalLauncher,
) -> LoginTerminalOutcome {
    let words = command.words();
    let line = command.line();
    let changes =
        pre_apprun_changes(&|name: &str| environment.env.expose(name).map(str::to_string));
    let restored = restored_env(&environment.env, &changes);
    let path = plugin_path_value(&restored, &environment.settings.extra_path);
    let lookup_env = |name: &str| restored.expose(name).map(str::to_string);
    let find = |name: &str| resolve_program(name, &restored, &environment.settings.extra_path);
    let invalid = || LoginTerminalOutcome::Failed {
        code: Code::ExecInvalidArgument,
        params: Params::new(),
    };

    if environment.platform == Platform::Windows {
        // No script on Windows: the words go through `wt.exe` or PowerShell, with the
        // `PATH` of plugins in the environment of the terminal.
        if !words.iter().all(|word| windows_safe(word)) {
            return invalid();
        }
        let argv: Vec<OsString> = words.iter().map(OsString::from).collect();
        let candidates = terminal_candidates(
            environment.platform,
            LaunchTarget::Argv(&argv),
            None,
            &lookup_env,
            &find,
        );
        let mut changes = changes;
        if let Some(path) = &path {
            changes.push(EnvChange::Set(
                "PATH".to_string(),
                path.to_string_lossy().into_owned(),
            ));
        }
        let outcome = launch_first(Purpose::Login, candidates, &changes, &line, launcher, None);
        return login_outcome(outcome);
    }

    let place = ScriptPlace::of(environment, &restored);
    let failed = || LoginTerminalOutcome::Failed {
        code: Code::ExecScriptFailed,
        params: script_failed_params(&place.folder),
    };
    let catalog_texts = kd_catalog::Catalog::new(language).login_script_texts(&line);
    let texts = LoginScriptTexts {
        header: catalog_texts.header,
        retry: catalog_texts.retry,
        press_enter: catalog_texts.press_enter,
    };
    let Ok((script_path, mut file)) = create_script_file(&place.folder, "kd-login", place.suffix)
    else {
        return failed();
    };
    let plan = LoginPlan {
        path,
        command: words,
        script_path: script_path.clone(),
        delete_at: place.delete_at,
    };
    let bytes = match login_script(&plan, &texts) {
        Ok(bytes) => bytes,
        Err(ExecScriptError::InvalidArgument | ExecScriptError::InvalidTemplate) => {
            drop(file);
            let _ = std::fs::remove_file(&script_path);
            return invalid();
        }
    };
    let written = file.write_all(&bytes).and_then(|()| file.sync_all());
    drop(file);
    if written.is_err() {
        let _ = std::fs::remove_file(&script_path);
        return failed();
    }
    let candidates = terminal_candidates(
        environment.platform,
        LaunchTarget::Script(&script_path),
        environment.settings.terminal_command.as_deref(),
        &lookup_env,
        &find,
    );
    let outcome = launch_first(
        Purpose::Login,
        candidates,
        &changes,
        &line,
        launcher,
        Some(&script_path),
    );
    login_outcome(outcome)
}

/// The outcome of [`run_login`] as the UI gets it.
fn login_outcome(outcome: ExecOutcome) -> LoginTerminalOutcome {
    match outcome {
        ExecOutcome::Launched { terminal } => LoginTerminalOutcome::Launched { terminal },
        ExecOutcome::Copied {
            command,
            copied,
            code,
        } => LoginTerminalOutcome::Copied {
            command,
            copied,
            code,
        },
        ExecOutcome::Unavailable { code, params } | ExecOutcome::Failed { code, params } => {
            LoginTerminalOutcome::Failed { code, params }
        }
    }
}

/// What a terminal is opened for (the log line names it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Purpose {
    /// A shell in a container.
    Exec,
    /// The login command of a failed connection.
    Login,
    /// `kubectl drain` of a Node.
    Drain,
}

impl Purpose {
    fn name(self) -> &'static str {
        match self {
            Purpose::Exec => "exec",
            Purpose::Login => "login",
            Purpose::Drain => "drain",
        }
    }
}

/// Where a script goes on this platform, and when it deletes itself.
struct ScriptPlace {
    /// `.command` on macOS (Terminal opens it), `.sh` elsewhere.
    suffix: &'static str,
    /// At launch on macOS, at its exit elsewhere.
    delete_at: DeleteAt,
    /// The script folder of the configuration, else `$TMPDIR` (macOS) or
    /// `$XDG_RUNTIME_DIR` (Linux) of the resolved environment, else the private folder of
    /// the app.
    folder: PathBuf,
}

impl ScriptPlace {
    fn of(environment: &ExecEnvironment, restored: &ResolvedEnv) -> ScriptPlace {
        let (suffix, delete_at, dir) = match environment.platform {
            Platform::MacOs => (".command", DeleteAt::Launch, "TMPDIR"),
            Platform::Linux | Platform::Windows => (".sh", DeleteAt::Exit, "XDG_RUNTIME_DIR"),
        };
        let folder = environment
            .script_dir
            .clone()
            .or_else(|| {
                restored
                    .expose(dir)
                    .map(PathBuf::from)
                    .filter(|folder| folder.is_absolute() && folder.is_dir())
            })
            .unwrap_or_else(|| environment.fallback_dir.clone());
        ScriptPlace {
            suffix,
            delete_at,
            folder,
        }
    }
}

/// The parameters of `exec.script_failed`: the folder.
fn script_failed_params(folder: &Path) -> Params {
    Params::from([(param::PATH.to_string(), folder.display().to_string())])
}

/// `changes`, then the `KUBECONFIG` of the files the app loaded and the `PATH` of exec
/// plugins: what a script exports, for a terminal that runs kubectl without one.
fn kubectl_changes(
    mut changes: Vec<EnvChange>,
    kubeconfig: &[PathBuf],
    path: Option<&OsStr>,
) -> Vec<EnvChange> {
    let kubeconfig = kubeconfig_value(kubeconfig);
    for (name, value) in [("KUBECONFIG", kubeconfig.as_deref()), ("PATH", path)] {
        if let Some(value) = value {
            let value = value.to_string_lossy().into_owned();
            changes.push(EnvChange::Set(name.to_string(), value));
        }
    }
    changes
}

/// Tries each candidate; the first that starts wins. When none starts, the script is
/// deleted and the command goes to the clipboard.
fn launch_first(
    purpose: Purpose,
    candidates: Vec<LaunchCommand>,
    changes: &[EnvChange],
    command_line: &str,
    launcher: &dyn TerminalLauncher,
    script_path: Option<&Path>,
) -> ExecOutcome {
    let mut code = Code::ExecTerminalNotFound;
    for mut candidate in candidates {
        for change in changes {
            match change {
                EnvChange::Set(name, value) => {
                    candidate.env_set.push((name.clone(), value.clone()))
                }
                EnvChange::Unset(name) => candidate.env_remove.push(name.clone()),
            }
        }
        match launcher.launch(&candidate) {
            LaunchResult::Started => {
                tracing::info!(terminal = %candidate.label, "{} terminal opened", purpose.name());
                return ExecOutcome::Launched {
                    terminal: candidate.label,
                };
            }
            LaunchResult::NotFound => {}
            LaunchResult::Failed { exit_code } => {
                tracing::info!(
                    terminal = %candidate.label,
                    ?exit_code,
                    "{} terminal failed",
                    purpose.name()
                );
                code = Code::ExecLaunchFailed;
            }
        }
    }
    if let Some(script_path) = script_path {
        let _ = std::fs::remove_file(script_path);
    }
    let copied = launcher.copy_to_clipboard(command_line);
    ExecOutcome::Copied {
        command: command_line.to_string(),
        copied,
        code,
    }
}

/// The lines of the script in `language`, from the catalog.
fn script_texts(language: Locale, target: &ExecTarget, debug_line: &str) -> ScriptTexts {
    let catalog = kd_catalog::Catalog::new(language);
    let texts = catalog.exec_script_texts(kd_catalog::ExecScriptValues {
        namespace: &target.namespace,
        pod: &target.pod,
        container: &target.container,
        context: &target.context,
        debug_command: debug_line,
    });
    ScriptTexts {
        header: texts.header,
        no_shell_hint: texts.no_shell_hint,
        press_enter: texts.press_enter,
    }
}

/// What runs one port-forward: kubectl found as an exec finds it, with `args`, every
/// variable of the resolved environment (from before AppRun), the `PATH` of exec
/// plugins and the `KUBECONFIG` of the files the app loaded. `None` when kubectl is not
/// found.
pub(crate) fn forward_command(
    environment: &ExecEnvironment,
    args: Vec<String>,
) -> Option<ForwardCommand> {
    let changes =
        pre_apprun_changes(&|name: &str| environment.env.expose(name).map(str::to_string));
    let restored = restored_env(&environment.env, &changes);
    let kubectl = find_kubectl(&restored, &environment.settings, environment.platform)?;
    let path = plugin_path_value(&restored, &environment.settings.extra_path);
    let kubeconfig = kubeconfig_value(&environment.kubeconfig);
    Some(ForwardCommand::new(
        kubectl, args, &restored, path, kubeconfig,
    ))
}

/// `helm`, found and started as kubectl is: every variable of the resolved environment (from
/// before AppRun), the `PATH` of exec plugins and the `KUBECONFIG` of the files the app
/// loaded. `None` when it is not found.
pub(crate) fn find_helm(environment: &ExecEnvironment) -> Option<Helm> {
    let name = match environment.platform {
        Platform::Windows => "helm.exe",
        Platform::MacOs | Platform::Linux => "helm",
    };
    let changes =
        pre_apprun_changes(&|name: &str| environment.env.expose(name).map(str::to_string));
    let restored = restored_env(&environment.env, &changes);
    let extra_path = &environment.settings.extra_path;
    let program = resolve_program(name, &restored, extra_path)?;
    let path = plugin_path_value(&restored, extra_path);
    let kubeconfig = kubeconfig_value(&environment.kubeconfig);
    Some(Helm::new(program, &restored, path, kubeconfig))
}

/// `env` with `changes` applied (the environment from before AppRun).
fn restored_env(env: &ResolvedEnv, changes: &[EnvChange]) -> ResolvedEnv {
    if changes.is_empty() {
        return env.clone();
    }
    let mut pairs: Vec<(String, String)> = env
        .iter_exposed()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
    for change in changes {
        match change {
            EnvChange::Set(name, value) => {
                pairs.retain(|(known, _)| known != name);
                pairs.push((name.clone(), value.clone()));
            }
            EnvChange::Unset(name) => pairs.retain(|(known, _)| known != name),
        }
    }
    ResolvedEnv::from_pairs(pairs)
}

/// Number of the next script name of this process.
static NEXT_SCRIPT: AtomicU64 = AtomicU64::new(0);

/// Creates a new script file `<prefix>-…<suffix>` in `folder` with `O_EXCL` and mode
/// 0700: a name that exists already is never opened (another one is tried).
fn create_script_file(
    folder: &Path,
    prefix: &str,
    suffix: &str,
) -> std::io::Result<(PathBuf, std::fs::File)> {
    create_private_folder(folder)?;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.subsec_nanos())
        .unwrap_or_default();
    let mut last_error = std::io::Error::other("no script name left");
    for _ in 0..16 {
        let number = NEXT_SCRIPT.fetch_add(1, Ordering::Relaxed);
        let name = format!(
            "{prefix}-{}-{nanos:08x}-{number}{suffix}",
            std::process::id()
        );
        let path = folder.join(name);
        match open_new_private(&path) {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                last_error = error;
            }
            Err(error) => return Err(error),
        }
    }
    Err(last_error)
}

/// Opens `path` as a new file (`O_CREAT | O_EXCL`), mode 0700 on Unix.
pub(crate) fn open_new_private(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o700);
    }
    options.open(path)
}

/// Creates `folder` (mode 0700) when it does not exist; an existing folder is used as
/// it is (`$TMPDIR` and `$XDG_RUNTIME_DIR` are already private).
fn create_private_folder(folder: &Path) -> std::io::Result<()> {
    if folder.is_dir() {
        return Ok(());
    }
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(folder)
}

#[cfg(test)]
mod tests;
