//! One exec with a recording launcher: no window opens, no kubectl runs. The fake
//! `kubectl` is an empty executable file that is only found, never started.

use std::sync::Mutex;

use kd_api::Kind;

use super::*;

/// A launcher that records what it was asked and answers per terminal label.
struct Recorder {
    answers: Vec<(String, LaunchResult)>,
    launched: Mutex<Vec<LaunchCommand>>,
    copied: Mutex<Vec<String>>,
    clipboard_works: bool,
}

impl Recorder {
    fn new(answers: &[(&str, LaunchResult)], clipboard_works: bool) -> Self {
        Recorder {
            answers: answers
                .iter()
                .map(|(label, result)| (label.to_string(), *result))
                .collect(),
            launched: Mutex::new(Vec::new()),
            copied: Mutex::new(Vec::new()),
            clipboard_works,
        }
    }

    fn launched(&self) -> Vec<LaunchCommand> {
        self.launched
            .lock()
            .map(|list| list.clone())
            .unwrap_or_default()
    }

    fn copied(&self) -> Vec<String> {
        self.copied
            .lock()
            .map(|list| list.clone())
            .unwrap_or_default()
    }
}

impl TerminalLauncher for Recorder {
    fn launch(&self, command: &LaunchCommand) -> LaunchResult {
        if let Ok(mut list) = self.launched.lock() {
            list.push(command.clone());
        }
        self.answers
            .iter()
            .find(|(label, _)| *label == command.label)
            .map(|(_, result)| *result)
            .unwrap_or(LaunchResult::NotFound)
    }

    fn copy_to_clipboard(&self, text: &str) -> bool {
        if let Ok(mut list) = self.copied.lock() {
            list.push(text.to_string());
        }
        self.clipboard_works
    }
}

/// A temp folder with a `bin/kubectl` that is never run, and a script folder.
struct Folders {
    dir: tempfile::TempDir,
}

impl Folders {
    fn new(with_kubectl: bool) -> Self {
        let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap_or_else(|error| panic!("{error}"));
        std::fs::create_dir_all(dir.path().join("scripts"))
            .unwrap_or_else(|error| panic!("{error}"));
        if with_kubectl {
            let kubectl = bin.join("kubectl");
            std::fs::write(&kubectl, "").unwrap_or_else(|error| panic!("{error}"));
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&kubectl, std::fs::Permissions::from_mode(0o700))
                    .unwrap_or_else(|error| panic!("{error}"));
            }
        }
        Folders { dir }
    }

    /// `bin/kubectl.exe`: only found on the PATH, never run.
    #[cfg(unix)]
    fn with_windows_kubectl() -> Self {
        use std::os::unix::fs::PermissionsExt;
        let folders = Folders::new(false);
        let kubectl = folders.bin().join("kubectl.exe");
        std::fs::write(&kubectl, "").expect("kubectl.exe written");
        std::fs::set_permissions(&kubectl, std::fs::Permissions::from_mode(0o700))
            .expect("kubectl.exe executable");
        folders
    }

    fn bin(&self) -> PathBuf {
        self.dir.path().join("bin")
    }

    fn scripts(&self) -> PathBuf {
        self.dir.path().join("scripts")
    }

    fn environment(&self, platform: Platform, extra: &[(&str, String)]) -> ExecEnvironment {
        let mut pairs = vec![
            ("PATH".to_string(), self.bin().display().to_string()),
            ("AWS_PROFILE".to_string(), "prod-admin".to_string()),
            (
                "AWS_SECRET_ACCESS_KEY".to_string(),
                "kd-witness-aws-secret".to_string(),
            ),
        ];
        pairs.extend(
            extra
                .iter()
                .map(|(name, value)| (name.to_string(), value.clone())),
        );
        ExecEnvironment {
            env: ResolvedEnv::from_pairs(pairs),
            path_source: Some("zsh -il (0.4 s)".to_string()),
            kubeconfig: vec![
                PathBuf::from("/home/me/.kube/config"),
                PathBuf::from("/home/me/kube configs/prod.yaml"),
            ],
            context: "arn:aws:eks:eu-west-1:123456789012:cluster/payments".to_string(),
            settings: Settings::default(),
            platform,
            script_dir: None,
            fallback_dir: self.dir.path().join("fallback"),
        }
    }

    fn scripts_left(&self) -> Vec<PathBuf> {
        std::fs::read_dir(self.scripts())
            .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
            .unwrap_or_default()
    }
}

fn pod() -> ObjectKey {
    ObjectKey::namespaced(Kind::Pod, "payments", "api-0")
}

#[cfg(unix)]
#[test]
fn macos_writes_a_private_command_file_and_opens_terminal() {
    use std::os::unix::fs::PermissionsExt;
    let folders = Folders::new(true);
    let mut environment = folders.environment(Platform::MacOs, &[]);
    environment.script_dir = Some(folders.scripts());
    let launcher = Recorder::new(&[("Terminal", LaunchResult::Started)], true);
    let outcome = run_exec(
        &environment,
        &pod(),
        "app",
        ExecShellChoice::Settings,
        Locale::Fr,
        &launcher,
    );
    assert_eq!(
        outcome,
        ExecOutcome::Launched {
            terminal: "Terminal".to_string()
        }
    );
    let launched = launcher.launched();
    assert_eq!(launched.len(), 1);
    assert_eq!(launched[0].program, PathBuf::from("/usr/bin/open"));
    let script = PathBuf::from(&launched[0].args[2]);
    assert!(script.starts_with(folders.scripts()));
    assert_eq!(script.extension().and_then(|e| e.to_str()), Some("command"));
    // The script exists until Terminal runs it (it deletes itself at launch).
    let mode = std::fs::metadata(&script)
        .map(|metadata| metadata.permissions().mode() & 0o777)
        .unwrap_or_default();
    assert_eq!(mode, 0o700);
    let text = std::fs::read_to_string(&script).unwrap_or_default();
    let kubectl = folders.bin().join("kubectl");
    assert!(text.contains(&format!(
        "'{}' '--context=arn:aws:eks:eu-west-1:123456789012:cluster/payments' \
         '--namespace=payments' 'exec' '-it' 'api-0' '-c' 'app' '--' 'sh'",
        kubectl.display()
    )));
    assert!(
        text.contains(
            "export KUBECONFIG='/home/me/.kube/config:/home/me/kube configs/prod.yaml'\n"
        )
    );
    assert!(text.contains(&format!("export PATH='{}'\n", folders.bin().display())));
    assert!(text.contains("export AWS_PROFILE='prod-admin'\n"));
    assert!(text.contains("\nrm -f -- \"$kd_script\"\n"));
    // The hint and the prompt come from the catalog, in the language of the request
    // (French here, with its typography: a no-break space before "?").
    assert!(text.contains("pas de shell dans ce conteneur\u{a0}? essayez"));
    assert!(text.contains("kubectl debug -it api-0 --image=busybox:1.36 --target=app"));
    assert!(text.contains("Appuyez sur Entrée pour fermer"));
    // No secret of the environment goes into the script.
    assert!(!text.contains("kd-witness-aws-secret"));
    let _ = std::fs::remove_file(script);
}

/// The lines the script prints follow the language of the request; nothing else in the
/// script changes with it.
#[cfg(unix)]
#[test]
fn the_script_prints_its_lines_in_the_language_of_the_request() {
    let folders = Folders::new(true);
    let mut environment = folders.environment(Platform::MacOs, &[]);
    environment.script_dir = Some(folders.scripts());
    // The script of one exec, its own path replaced (every script has its own name).
    let script_in = |language: Locale| {
        let launcher = Recorder::new(&[("Terminal", LaunchResult::Started)], true);
        let outcome = run_exec(
            &environment,
            &pod(),
            "app",
            ExecShellChoice::Settings,
            language,
            &launcher,
        );
        assert!(
            matches!(outcome, ExecOutcome::Launched { .. }),
            "{outcome:?}"
        );
        let script = PathBuf::from(&launcher.launched()[0].args[2]);
        let text = std::fs::read_to_string(&script).unwrap_or_default();
        let _ = std::fs::remove_file(&script);
        text.replace(&script.display().to_string(), "<script>")
    };
    let target = target_for(&environment.context, &pod(), "app").expect("a target");
    let debug_line = debug_command_line(&target).expect("the debug line");
    // The three lines of `language`, as the script quotes them.
    let lines = |language: Locale| {
        let texts =
            kd_catalog::Catalog::new(language).exec_script_texts(kd_catalog::ExecScriptValues {
                namespace: &target.namespace,
                pod: &target.pod,
                container: &target.container,
                context: &target.context,
                debug_command: &debug_line,
            });
        [texts.header, texts.no_shell_hint, texts.press_enter]
            .map(|line| kd_core::exec_script::sh_quote_str(&line).expect("quoted"))
    };
    let english = script_in(Locale::En);
    let french = script_in(Locale::Fr);
    for line in lines(Locale::En) {
        assert!(english.contains(&line), "{line} not in {english}");
    }
    for line in lines(Locale::Fr) {
        assert!(french.contains(&line), "{line} not in {french}");
    }
    // French typography is French only.
    assert!(!english.contains('\u{a0}'));
    assert_ne!(english, french);
    // The French script with the English lines is the English script.
    let mut swapped = french.clone();
    for (french_line, english_line) in lines(Locale::Fr).iter().zip(lines(Locale::En)) {
        swapped = swapped.replace(french_line.as_str(), &english_line);
    }
    assert_eq!(swapped, english);
}

#[cfg(unix)]
#[test]
fn linux_uses_xdg_runtime_dir_and_falls_back_to_the_clipboard() {
    let folders = Folders::new(true);
    let environment = folders.environment(
        Platform::Linux,
        &[("XDG_RUNTIME_DIR", folders.scripts().display().to_string())],
    );
    let launcher = Recorder::new(&[], true);
    let outcome = run_exec(
        &environment,
        &pod(),
        "app",
        ExecShellChoice::Bash,
        Locale::En,
        &launcher,
    );
    let ExecOutcome::Copied {
        command,
        copied,
        code,
    } = outcome
    else {
        panic!("{outcome:?}");
    };
    assert!(copied);
    assert_eq!(code, Code::ExecTerminalNotFound);
    assert_eq!(
        command,
        "KUBECONFIG='/home/me/.kube/config:/home/me/kube configs/prod.yaml' kubectl \
         --context=arn:aws:eks:eu-west-1:123456789012:cluster/payments --namespace=payments \
         exec -it api-0 -c app -- bash"
    );
    assert_eq!(launcher.copied(), [command]);
    // Every Linux terminal was tried, each on a `.sh` script in $XDG_RUNTIME_DIR.
    let labels: Vec<String> = launcher
        .launched()
        .iter()
        .map(|c| c.label.clone())
        .collect();
    assert_eq!(
        labels,
        [
            "x-terminal-emulator",
            "gnome-terminal",
            "konsole",
            "alacritty",
            "kitty",
            "wezterm"
        ]
    );
    let first = &launcher.launched()[0];
    let script = PathBuf::from(&first.args[2]);
    assert!(script.starts_with(folders.scripts()));
    assert_eq!(script.extension().and_then(|e| e.to_str()), Some("sh"));
    // The script of a terminal that never started is deleted at once.
    assert!(folders.scripts_left().is_empty());
}

#[cfg(unix)]
#[test]
fn a_failing_terminal_says_launch_failed_and_the_template_is_used_alone() {
    let folders = Folders::new(true);
    let mut environment = folders.environment(Platform::MacOs, &[]);
    environment.script_dir = Some(folders.scripts());
    environment.settings.terminal_command = Some("open -a iTerm {script}".to_string());
    let launcher = Recorder::new(
        &[(
            "open -a iTerm {script}",
            LaunchResult::Failed { exit_code: Some(1) },
        )],
        false,
    );
    let outcome = run_exec(
        &environment,
        &pod(),
        "app",
        ExecShellChoice::Sh,
        Locale::En,
        &launcher,
    );
    assert!(
        matches!(
            &outcome,
            ExecOutcome::Copied {
                copied: false,
                code: Code::ExecLaunchFailed,
                ..
            }
        ),
        "{outcome:?}"
    );
    assert_eq!(launcher.launched().len(), 1);
    assert!(folders.scripts_left().is_empty());
}

#[test]
fn a_missing_kubectl_and_bad_values_are_refused_before_any_file() {
    let folders = Folders::new(false);
    let mut environment = folders.environment(Platform::MacOs, &[]);
    environment.script_dir = Some(folders.scripts());
    let launcher = Recorder::new(&[], true);
    let outcome = run_exec(
        &environment,
        &pod(),
        "app",
        ExecShellChoice::Sh,
        Locale::En,
        &launcher,
    );
    let ExecOutcome::Unavailable { code, params } = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(code, Code::ExecKubectlNotFound);
    assert!(
        params
            .get(param::COMMAND)
            .is_some_and(|command| command.contains(" exec -it "))
    );
    assert_eq!(
        params.get(param::PATH).map(String::as_str),
        Some("zsh -il (0.4 s)")
    );

    let folders = Folders::new(true);
    let mut environment = folders.environment(Platform::MacOs, &[]);
    environment.script_dir = Some(folders.scripts());
    for container in ["app\nrm -rf ~", "app\0", "-it"] {
        let outcome = run_exec(
            &environment,
            &pod(),
            container,
            ExecShellChoice::Sh,
            Locale::En,
            &launcher,
        );
        assert_eq!(
            outcome,
            ExecOutcome::Unavailable {
                code: Code::ExecInvalidArgument,
                params: Params::new()
            },
            "{container:?}"
        );
    }
    environment.context = "dev\nrm".to_string();
    let outcome = run_exec(
        &environment,
        &pod(),
        "app",
        ExecShellChoice::Sh,
        Locale::En,
        &launcher,
    );
    assert!(matches!(
        outcome,
        ExecOutcome::Unavailable {
            code: Code::ExecInvalidArgument,
            ..
        }
    ));
    assert!(launcher.launched().is_empty());
    assert!(folders.scripts_left().is_empty());
}

/// No `KUBECONFIG` can hold a path with a `:`: without it kubectl would read the default
/// file, so nothing starts and no script is written.
#[cfg(unix)]
#[test]
fn a_kubeconfig_path_that_no_list_can_hold_starts_nothing() {
    let folders = Folders::new(true);
    let mut environment = folders.environment(Platform::MacOs, &[]);
    environment.script_dir = Some(folders.scripts());
    environment.kubeconfig = vec![PathBuf::from("/home/me/24:12/prod.yaml")];
    let launcher = Recorder::new(&[("Terminal", LaunchResult::Started)], true);
    let refused = ExecOutcome::Unavailable {
        code: Code::ExecInvalidArgument,
        params: Params::new(),
    };
    let shell = ExecShellChoice::Sh;
    let exec = run_exec(&environment, &pod(), "app", shell, Locale::En, &launcher);
    assert_eq!(exec, refused);
    let node = ObjectKey::cluster(Kind::Resource(kd_api::ResourceId::of("", "nodes")), "n1");
    assert_eq!(
        run_drain(&environment, &node, Locale::En, &launcher),
        refused
    );
    assert!(launcher.launched().is_empty() && launcher.copied().is_empty());
    assert!(folders.scripts_left().is_empty());
}

#[test]
fn script_files_are_created_exclusively() {
    let folders = Folders::new(false);
    let path = folders.scripts().join("taken.sh");
    let first = open_new_private(&path);
    assert!(first.is_ok());
    let second = open_new_private(&path);
    assert_eq!(
        second.err().map(|error| error.kind()),
        Some(std::io::ErrorKind::AlreadyExists)
    );
    let (one, _) = create_script_file(&folders.scripts(), "kd-exec", ".sh")
        .unwrap_or_else(|error| panic!("{error}"));
    let (two, _) = create_script_file(&folders.scripts(), "kd-exec", ".sh")
        .unwrap_or_else(|error| panic!("{error}"));
    assert_ne!(one, two);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&one)
            .map(|metadata| metadata.permissions().mode() & 0o777)
            .unwrap_or_default();
        assert_eq!(mode, 0o700);
    }
}

#[cfg(unix)]
#[test]
fn the_apprun_environment_is_restored_for_the_terminal_and_the_script() {
    let folders = Folders::new(true);
    let app_dir = "/tmp/.mount_kdAPP".to_string();
    let mut environment = folders.environment(
        Platform::MacOs,
        &[
            ("APPDIR", app_dir.clone()),
            ("LD_LIBRARY_PATH", format!("{app_dir}/usr/lib")),
        ],
    );
    environment.script_dir = Some(folders.scripts());
    environment.env.clone_from(&ResolvedEnv::from_pairs(
        environment
            .env
            .iter_exposed()
            .map(|(name, value)| {
                let value = if name == "PATH" {
                    format!("{app_dir}/usr/bin:{value}")
                } else {
                    value.to_string()
                };
                (name.to_string(), value)
            })
            .collect::<Vec<_>>(),
    ));
    let launcher = Recorder::new(&[("Terminal", LaunchResult::Started)], true);
    let outcome = run_exec(
        &environment,
        &pod(),
        "app",
        ExecShellChoice::Sh,
        Locale::En,
        &launcher,
    );
    assert!(
        matches!(outcome, ExecOutcome::Launched { .. }),
        "{outcome:?}"
    );
    let launched = launcher.launched();
    assert!(
        launched[0]
            .env_remove
            .contains(&"LD_LIBRARY_PATH".to_string())
    );
    assert!(launched[0].env_remove.contains(&"APPDIR".to_string()));
    let script = PathBuf::from(&launched[0].args[2]);
    let text = std::fs::read_to_string(&script).unwrap_or_default();
    assert!(text.contains("unset LD_LIBRARY_PATH\n"));
    assert!(text.contains(&format!("export PATH='{}'\n", folders.bin().display())));
    let _ = std::fs::remove_file(script);
}

#[test]
fn shells_follow_the_choice_and_the_settings() {
    let mut settings = Settings::default();
    assert_eq!(
        program_for(ExecShellChoice::Settings, &settings),
        ExecProgram::Shell("sh".to_string())
    );
    assert_eq!(
        program_for(ExecShellChoice::KubectlDebug, &settings),
        ExecProgram::KubectlDebug(None)
    );
    settings.exec_shell =
        ExecShell::KubectlDebug("kubectl debug -it {pod} --image=alpine".to_string());
    assert_eq!(
        program_for(ExecShellChoice::Settings, &settings),
        ExecProgram::KubectlDebug(Some("kubectl debug -it {pod} --image=alpine".to_string()))
    );
    assert_eq!(
        program_for(ExecShellChoice::Bash, &settings),
        ExecProgram::Shell("bash".to_string())
    );
}

#[cfg(unix)]
#[test]
fn windows_refuses_values_its_terminals_could_read_as_syntax() {
    let folders = Folders::with_windows_kubectl();
    let mut environment = folders.environment(Platform::Windows, &[]);
    let launcher = Recorder::new(&[("wt.exe", LaunchResult::Started)], false);
    // An EKS ARN is fine.
    let outcome = run_exec(
        &environment,
        &pod(),
        "app",
        ExecShellChoice::Sh,
        Locale::En,
        &launcher,
    );
    assert_eq!(
        outcome,
        ExecOutcome::Launched {
            terminal: "wt.exe".to_string()
        }
    );
    assert_eq!(launcher.launched().len(), 1);
    for context in [
        "x\u{2019}; calc; \u{2019}",
        "a;calc.exe",
        "dev`calc`",
        "dev$(calc)",
        "it's",
        "two words",
    ] {
        environment.context = context.to_string();
        let outcome = run_exec(
            &environment,
            &pod(),
            "app",
            ExecShellChoice::Sh,
            Locale::En,
            &launcher,
        );
        assert_eq!(
            outcome,
            ExecOutcome::Unavailable {
                code: Code::ExecInvalidArgument,
                params: Params::new()
            },
            "{context:?}"
        );
    }
    assert_eq!(
        launcher.launched().len(),
        1,
        "no terminal for a refused value"
    );
    assert!(windows_safe("gke_my-project_europe-west1-b_payments"));
    assert!(windows_safe("admin@payments.eu-west-1.eksctl.io"));
    assert!(!windows_safe(""));
}

/// No script on Windows: each terminal gets what the script exports elsewhere, or kubectl
/// would read its default file, where the same context name may be another cluster.
#[cfg(unix)]
#[test]
fn windows_terminals_get_the_kubeconfig_files_and_the_path() {
    let folders = Folders::with_windows_kubectl();
    let mut environment = folders.environment(Platform::Windows, &[]);
    environment.settings.extra_path = vec![PathBuf::from("/opt/extra/bin")];
    let node = ObjectKey::cluster(
        Kind::Resource(kd_api::ResourceId::of("", "nodes")),
        "worker-1",
    );
    // No terminal starts, so each one is tried.
    let tried = |environment: &ExecEnvironment| {
        let exec = Recorder::new(&[], true);
        run_exec(
            environment,
            &pod(),
            "app",
            ExecShellChoice::Sh,
            Locale::En,
            &exec,
        );
        let drain = Recorder::new(&[], true);
        run_drain(environment, &node, Locale::En, &drain);
        [("exec", exec.launched()), ("drain", drain.launched())]
    };
    let kubeconfig = (
        "KUBECONFIG".to_string(),
        "/home/me/.kube/config:/home/me/kube configs/prod.yaml".to_string(),
    );
    let path = (
        "PATH".to_string(),
        format!("{}:/opt/extra/bin", folders.bin().display()),
    );
    for (action, terminals) in tried(&environment) {
        let labels: Vec<&str> = terminals.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels, ["wt.exe", "PowerShell"], "{action}");
        for terminal in &terminals {
            assert_eq!(
                terminal.env_set,
                [kubeconfig.clone(), path.clone()],
                "{action} in {}",
                terminal.label
            );
        }
    }
    // Without a file, the variable is left alone.
    environment.kubeconfig.clear();
    for (action, terminals) in tried(&environment) {
        assert_eq!(
            terminals[0].env_set,
            std::slice::from_ref(&path),
            "{action}"
        );
    }
}

fn aws_login() -> LoginCommand {
    LoginCommand::AwsSso {
        profile: Some("prod-admin".to_string()),
    }
}

/// "Lancer dans un terminal": a private `.command` file with the `PATH` of plugins and
/// the login command, nothing else, and `open -a Terminal` on it.
#[cfg(unix)]
#[test]
fn the_login_script_holds_the_path_and_the_command_only() {
    use std::os::unix::fs::PermissionsExt;
    let folders = Folders::new(false);
    let mut environment = folders.environment(Platform::MacOs, &[]);
    environment.script_dir = Some(folders.scripts());
    environment.settings.extra_path = vec![PathBuf::from("/opt/extra/bin")];
    let launcher = Recorder::new(&[("Terminal", LaunchResult::Started)], true);
    let outcome = run_login(&environment, &aws_login(), Locale::Fr, &launcher);
    assert_eq!(
        outcome,
        LoginTerminalOutcome::Launched {
            terminal: "Terminal".to_string()
        }
    );
    let launched = launcher.launched();
    assert_eq!(launched.len(), 1);
    assert_eq!(launched[0].program, PathBuf::from("/usr/bin/open"));
    let script = PathBuf::from(&launched[0].args[2]);
    assert!(script.starts_with(folders.scripts()));
    assert_eq!(script.extension().and_then(|e| e.to_str()), Some("command"));
    let name = script
        .file_name()
        .map(|name| name.to_string_lossy().into_owned());
    assert!(name.is_some_and(|name| name.starts_with("kd-login-")));
    let mode = std::fs::metadata(&script)
        .map(|metadata| metadata.permissions().mode() & 0o777)
        .unwrap_or_default();
    assert_eq!(mode, 0o700);
    let text = std::fs::read_to_string(&script).unwrap_or_default();
    assert!(text.contains(&format!(
        "export PATH='{}:/opt/extra/bin'\n",
        folders.bin().display()
    )));
    assert!(
        text.contains("\n'aws' 'sso' 'login' '--profile' 'prod-admin'\n"),
        "{text}"
    );
    assert!(text.contains("\nrm -f -- \"$kd_script\"\n"));
    // Its lines are in the language of the request.
    assert!(text.contains("Reconnexion\u{a0}: aws sso login --profile prod-admin"));
    assert!(text.contains("cliquez sur «\u{a0}Réessayer\u{a0}»"));
    // PATH is the only variable it sets: no secret, no KUBECONFIG, no identity variable.
    assert_eq!(text.matches("export ").count(), 1, "{text}");
    for absent in [
        "kd-witness-aws-secret",
        "KUBECONFIG",
        "AWS_PROFILE",
        "kubectl",
    ] {
        assert!(!text.contains(absent), "{absent} in {text}");
    }
    let _ = std::fs::remove_file(script);
}

/// No terminal starts: the script is deleted and the login command goes to the
/// clipboard, as for an exec; a terminal that fails says so.
#[cfg(unix)]
#[test]
fn a_login_without_a_terminal_copies_the_command() {
    let folders = Folders::new(false);
    let environment = folders.environment(
        Platform::Linux,
        &[("XDG_RUNTIME_DIR", folders.scripts().display().to_string())],
    );
    let launcher = Recorder::new(&[], true);
    let outcome = run_login(
        &environment,
        &LoginCommand::GcloudAuth,
        Locale::En,
        &launcher,
    );
    assert_eq!(
        outcome,
        LoginTerminalOutcome::Copied {
            command: "gcloud auth login".to_string(),
            copied: true,
            code: Code::ExecTerminalNotFound,
        }
    );
    assert_eq!(launcher.copied(), ["gcloud auth login"]);
    assert_eq!(
        launcher.launched().len(),
        6,
        "every Linux terminal was tried"
    );
    let script = PathBuf::from(&launcher.launched()[0].args[2]);
    assert_eq!(script.extension().and_then(|e| e.to_str()), Some("sh"));
    assert!(folders.scripts_left().is_empty(), "the script is deleted");

    let mut environment = folders.environment(Platform::MacOs, &[]);
    environment.script_dir = Some(folders.scripts());
    let launcher = Recorder::new(
        &[("Terminal", LaunchResult::Failed { exit_code: Some(1) })],
        false,
    );
    let outcome = run_login(&environment, &LoginCommand::AzLogin, Locale::En, &launcher);
    assert_eq!(
        outcome,
        LoginTerminalOutcome::Copied {
            command: "az login".to_string(),
            copied: false,
            code: Code::ExecLaunchFailed,
        }
    );
    assert!(folders.scripts_left().is_empty());
}

/// A script folder that cannot be created: `exec.script_failed` with the folder, and
/// nothing launched.
#[cfg(unix)]
#[test]
fn a_login_script_that_cannot_be_written_launches_nothing() {
    let folders = Folders::new(false);
    let blocker = folders.dir.path().join("not-a-folder");
    std::fs::write(&blocker, "").unwrap_or_else(|error| panic!("{error}"));
    let mut environment = folders.environment(Platform::MacOs, &[]);
    environment.script_dir = Some(blocker.join("scripts"));
    let launcher = Recorder::new(&[("Terminal", LaunchResult::Started)], true);
    let outcome = run_login(&environment, &aws_login(), Locale::En, &launcher);
    let LoginTerminalOutcome::Failed { code, params } = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(code, Code::ExecScriptFailed);
    assert!(params.contains_key(param::PATH));
    assert!(launcher.launched().is_empty());
    assert!(launcher.copied().is_empty());
}

/// On Windows the terminal of a login gets the `PATH` of plugins, never the kubeconfig
/// files: a login reads none. A template waits for a script, so it is not used.
#[cfg(unix)]
#[test]
fn a_windows_login_gets_the_path_only() {
    let folders = Folders::new(false);
    let mut environment = folders.environment(Platform::Windows, &[]);
    environment.settings.terminal_command = Some("open -a iTerm {script}".to_string());
    let launcher = Recorder::new(&[("wt.exe", LaunchResult::Started)], true);
    let outcome = run_login(&environment, &aws_login(), Locale::En, &launcher);
    assert_eq!(
        outcome,
        LoginTerminalOutcome::Launched {
            terminal: "wt.exe".to_string()
        }
    );
    assert_eq!(
        launcher.launched()[0].env_set,
        [("PATH".to_string(), folders.bin().display().to_string())]
    );
}

/// A word that cannot go on a command line of Windows or into a script: nothing launched,
/// copied or left on the disk.
#[test]
fn a_login_word_that_cannot_be_written_is_refused() {
    let folders = Folders::new(false);
    for (platform, profile) in [
        (Platform::Windows, "a;calc.exe"),
        (Platform::MacOs, "prod\nrm"),
    ] {
        let mut environment = folders.environment(platform, &[]);
        environment.script_dir = Some(folders.scripts());
        let command = LoginCommand::AwsSso {
            profile: Some(profile.to_string()),
        };
        let launcher = Recorder::new(&[("wt.exe", LaunchResult::Started)], true);
        let outcome = run_login(&environment, &command, Locale::En, &launcher);
        assert_eq!(
            outcome,
            LoginTerminalOutcome::Failed {
                code: Code::ExecInvalidArgument,
                params: Params::new()
            },
            "{platform:?}"
        );
        assert!(launcher.launched().is_empty());
        assert!(launcher.copied().is_empty());
        assert!(folders.scripts_left().is_empty());
    }
}
