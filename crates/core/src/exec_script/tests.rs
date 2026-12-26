//! Tests of the exec script: golden content, quoting of arbitrary bytes (checked by
//! `/bin/sh` itself), NUL and newline refused, AppRun restored, and the hint conditions
//! run for real with a fake `kubectl` written by the test (never the real one).

use proptest::prelude::*;

use super::*;

fn target(context: &str) -> ExecTarget {
    ExecTarget {
        context: context.to_string(),
        namespace: "payments".to_string(),
        pod: "api-0".to_string(),
        container: "app".to_string(),
    }
}

fn texts() -> ScriptTexts {
    ScriptTexts {
        header: "Shell dans payments/api-0 (app) · contexte prod".to_string(),
        no_shell_hint: "pas de shell dans ce conteneur ? essayez kubectl debug".to_string(),
        press_enter: "Appuyez sur Entrée pour fermer".to_string(),
    }
}

fn plan(context: &str, script_path: &str, delete_at: DeleteAt) -> ExecPlan {
    ExecPlan {
        kubectl: PathBuf::from("/usr/local/bin/kubectl"),
        kubeconfig: vec![
            PathBuf::from("/Users/me/.kube/config"),
            PathBuf::from("/Users/me/kube configs/prod.yaml"),
        ],
        path: Some(OsString::from("/usr/local/bin:/usr/bin:/bin")),
        identity: vec![("AWS_PROFILE".to_string(), "prod-admin".to_string())],
        env_changes: Vec::new(),
        target: target(context),
        program: ExecProgram::Shell("sh".to_string()),
        script_path: PathBuf::from(script_path),
        delete_at,
    }
}

fn script_text(plan: &ExecPlan) -> String {
    let bytes = script(plan, &texts()).unwrap_or_else(|error| panic!("{error}"));
    String::from_utf8(bytes).unwrap_or_else(|error| panic!("{error}"))
}

#[test]
fn the_script_of_an_eks_context_is_the_golden_one() {
    let arn = "arn:aws:eks:eu-west-1:123456789012:cluster/payments";
    let text = script_text(&plan(
        arn,
        "/var/folders/x/T/kd-exec-1.command",
        DeleteAt::Launch,
    ));
    let expected = r#"#!/bin/sh
# Kubetaro exec script: written for one terminal, deleted after use.
kd_script='/var/folders/x/T/kd-exec-1.command'
kd_log=
kd_cleanup() { [ -n "$kd_log" ] && rm -f -- "$kd_log"; }
rm -f -- "$kd_script"
trap 'kd_cleanup' EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM
export PATH='/usr/local/bin:/usr/bin:/bin'
export KUBECONFIG='/Users/me/.kube/config:/Users/me/kube configs/prod.yaml'
export AWS_PROFILE='prod-admin'
printf '%s\n' 'Shell dans payments/api-0 (app) · contexte prod'
kd_log=$(mktemp '/var/folders/x/T/kd-exec-log.XXXXXX' 2>/dev/null) || kd_log=
if [ -n "$kd_log" ]; then
  exec 3>&1
  kd_status=$( { { '/usr/local/bin/kubectl' '--context=arn:aws:eks:eu-west-1:123456789012:cluster/payments' '--namespace=payments' 'exec' '-it' 'api-0' '-c' 'app' '--' 'sh' 2>&1 1>&3 3>&- 4>&-; echo "$?" >&4; } | tee "$kd_log" >&2 3>&- 4>&-; } 4>&1 )
  exec 3>&-
else
  '/usr/local/bin/kubectl' '--context=arn:aws:eks:eu-west-1:123456789012:cluster/payments' '--namespace=payments' 'exec' '-it' 'api-0' '-c' 'app' '--' 'sh'
  kd_status=$?
fi
kd_hint=no
case "$kd_status" in 126|127) kd_hint=yes ;; esac
if [ -n "$kd_log" ] && grep -q 'executable file not found' "$kd_log" 2>/dev/null; then kd_hint=yes; fi
if [ "$kd_hint" = yes ]; then
  printf '%s\n' 'pas de shell dans ce conteneur ? essayez kubectl debug'
  printf '%s ' 'Appuyez sur Entrée pour fermer'
  read kd_answer
fi
exit "${kd_status:-1}"
"#;
    assert_eq!(text, expected);
}

#[test]
fn linux_scripts_delete_themselves_at_exit() {
    let text = script_text(&plan("dev", "/run/user/1000/kd-exec-1.sh", DeleteAt::Exit));
    assert!(text.contains("trap 'kd_cleanup; rm -f -- \"$kd_script\"' EXIT\n"));
    assert!(!text.contains("\nrm -f -- \"$kd_script\"\n"));
}

#[test]
fn quotes_unicode_and_spaces_stay_one_word() {
    let mut odd = plan(
        "it's prod · été",
        "/tmp/my dir/kd-exec.command",
        DeleteAt::Launch,
    );
    odd.target.pod = "api-0".to_string();
    odd.identity = vec![("AWS_PROFILE".to_string(), "jane's profile".to_string())];
    let text = script_text(&odd);
    assert!(text.contains(r"'--context=it'\''s prod · été'"), "{text}");
    assert!(text.contains(r"export AWS_PROFILE='jane'\''s profile'"));
    assert!(text.contains("kd_script='/tmp/my dir/kd-exec.command'"));
    assert!(text.contains("mktemp '/tmp/my dir/kd-exec-log.XXXXXX'"));
}

#[test]
fn nul_and_newline_are_refused_everywhere() {
    for bad in ["prod\nrm -rf ~", "prod\0x"] {
        let mut wrong = plan(bad, "/tmp/kd-exec.command", DeleteAt::Launch);
        assert_eq!(
            script(&wrong, &texts()).err(),
            Some(ExecScriptError::InvalidArgument),
            "{bad:?}"
        );
        wrong = plan("prod", "/tmp/kd-exec.command", DeleteAt::Launch);
        wrong.identity = vec![("AWS_PROFILE".to_string(), bad.to_string())];
        assert_eq!(
            script(&wrong, &texts()).err(),
            Some(ExecScriptError::InvalidArgument)
        );
        wrong = plan("prod", "/tmp/kd-exec.command", DeleteAt::Launch);
        wrong.kubeconfig = vec![PathBuf::from(format!("/tmp/{bad}"))];
        assert_eq!(
            script(&wrong, &texts()).err(),
            Some(ExecScriptError::InvalidArgument)
        );
        assert_eq!(
            copy_command_line(&[], &target(bad), &ExecProgram::Shell("sh".to_string())).err(),
            Some(ExecScriptError::InvalidArgument)
        );
    }
    let mut wrong = plan("prod", "/tmp/kd-exec.command", DeleteAt::Launch);
    wrong.env_changes = vec![EnvChange::Unset("LD_PRELOAD; rm".to_string())];
    assert_eq!(
        script(&wrong, &texts()).err(),
        Some(ExecScriptError::InvalidArgument)
    );
    assert_eq!(
        ExecScriptError::InvalidArgument.code(),
        Code::ExecInvalidArgument
    );
}

/// `KUBECONFIG` is a list with `:` between its paths: a path that holds one cannot go in it.
/// Without the list, kubectl would read `~/.kube/config`: nothing is made.
#[test]
fn a_kubeconfig_path_that_no_list_can_hold_is_refused_everywhere() {
    let files = vec![
        PathBuf::from("/Users/me/.kube/config"),
        PathBuf::from("/Users/me/24:12/prod.yaml"),
    ];
    let refused = Some(ExecScriptError::InvalidArgument);
    let mut exec = plan("prod", "/tmp/kd-exec.command", DeleteAt::Launch);
    exec.kubeconfig.clone_from(&files);
    assert_eq!(script(&exec, &texts()).err(), refused);
    let mut drain = drain_plan("prod", "/tmp/kd-drain.command", DeleteAt::Launch);
    drain.kubeconfig.clone_from(&files);
    assert_eq!(drain_script(&drain, &drain_texts()).err(), refused);
    let shell = ExecProgram::Shell("sh".to_string());
    assert_eq!(
        copy_command_line(&files, &target("prod"), &shell).err(),
        refused
    );
    assert_eq!(drain_copy_line(&files, "prod", "worker-1").err(), refused);
    // No file at all is not an error: kubectl finds its own.
    exec.kubeconfig.clear();
    assert!(script_text(&exec).contains("\nunset KUBECONFIG\n"));
}

#[test]
fn the_hint_and_copied_commands_name_every_option() {
    let arn = "arn:aws:eks:eu-west-1:123456789012:cluster/payments";
    assert_eq!(
        debug_command_line(&target(arn)).ok().as_deref(),
        Some(
            "kubectl debug -it api-0 --image=busybox:1.36 --target=app \
             --namespace=payments --context=arn:aws:eks:eu-west-1:123456789012:cluster/payments"
        )
    );
    let files = [PathBuf::from("/a b/config")];
    assert_eq!(
        copy_command_line(
            &files,
            &target("dev"),
            &ExecProgram::Shell("bash".to_string())
        )
        .ok()
        .as_deref(),
        Some(
            "KUBECONFIG='/a b/config' kubectl --context=dev --namespace=payments exec \
             -it api-0 -c app -- bash"
        )
    );
}

/// What Windows copies is for PowerShell, which reads neither `NAME=value command` nor the
/// quotes of a POSIX shell.
#[test]
fn the_line_to_copy_on_windows_is_one_of_powershell() {
    let args = ["--context=it's; rm", "exec", "-it", "api-0", "--", "sh"].map(String::from);
    let line = |files: &[PathBuf]| copied_line(files, &args, true);
    assert_eq!(
        line(&[PathBuf::from("/a b/o\u{2019}k")]).ok().as_deref(),
        Some(
            "$env:KUBECONFIG = '/a b/o\u{2019}\u{2019}k'; kubectl '--context=it''s; rm' exec -it \
             api-0 -- sh"
        )
    );
    assert_eq!(
        line(&[]).ok().as_deref(),
        Some("kubectl '--context=it''s; rm' exec -it api-0 -- sh")
    );
    for word in ["a\nb", "a\rb", "a\0b"] {
        assert_eq!(powershell_word(word), Err(ExecScriptError::InvalidArgument));
    }
    for word in ["", "@x", "a,b", "$x", "a`b", "(x)", "{x}", "a%b"] {
        assert_eq!(powershell_word(word), Ok(format!("'{word}'")));
    }
}

#[test]
fn readable_words_stay_bare() {
    assert_eq!(sh_word("payments").ok().as_deref(), Some("payments"));
    assert_eq!(
        sh_word("--context=a:b/c").ok().as_deref(),
        Some("--context=a:b/c")
    );
    assert_eq!(sh_word("my ctx").ok().as_deref(), Some("'my ctx'"));
    assert_eq!(sh_word("it's").ok().as_deref(), Some(r"'it'\''s'"));
    assert_eq!(sh_word("").ok().as_deref(), Some("''"));
    assert_eq!(
        sh_word("a\nb").err(),
        Some(ExecScriptError::InvalidArgument)
    );
}

#[test]
fn debug_templates_get_their_values_and_both_options() {
    let args = expand_debug_template(
        "kubectl debug -it {pod} --image=busybox --target={container}",
        &target("dev"),
    );
    assert_eq!(
        args.ok(),
        Some(
            [
                "--context=dev",
                "--namespace=payments",
                "debug",
                "-it",
                "api-0",
                "--image=busybox",
                "--target=app",
            ]
            .map(str::to_string)
            .to_vec()
        )
    );
    let own = expand_debug_template("kubectl debug {pod} -n {namespace}", &target("dev"));
    assert_eq!(
        own.ok().map(|args| args.join(" ")),
        Some("--context=dev debug api-0 -n payments".to_string())
    );
    assert_eq!(
        expand_debug_template("rm -rf {pod}", &target("dev")).err(),
        Some(ExecScriptError::InvalidTemplate)
    );
    assert_eq!(
        kubectl_args(&target("dev"), &ExecProgram::KubectlDebug(None)).ok(),
        Some(debug_argv(&target("dev")))
    );
}

#[test]
fn apprun_changes_are_undone_for_child_processes() {
    let env = |name: &str| -> Option<String> {
        match name {
            "APPDIR" => Some("/tmp/.mount_kdXYZ".to_string()),
            "APPIMAGE" => Some("/home/me/kd.AppImage".to_string()),
            "LD_LIBRARY_PATH" => Some("/tmp/.mount_kdXYZ/usr/lib".to_string()),
            "PATH" => Some("/tmp/.mount_kdXYZ/usr/bin:/usr/bin:/bin".to_string()),
            "KD_APPRUN_ORIG_XDG_DATA_DIRS" => Some("/usr/share".to_string()),
            "XDG_DATA_DIRS" => Some("/tmp/.mount_kdXYZ/usr/share:/usr/share".to_string()),
            "KD_APPRUN_ORIG_GIO_MODULE_DIR" => Some(String::new()),
            _ => None,
        }
    };
    let changes = pre_apprun_changes(&env);
    assert!(changes.contains(&EnvChange::Unset("LD_LIBRARY_PATH".to_string())));
    assert!(changes.contains(&EnvChange::Set(
        "PATH".to_string(),
        "/usr/bin:/bin".to_string()
    )));
    assert!(changes.contains(&EnvChange::Set(
        "XDG_DATA_DIRS".to_string(),
        "/usr/share".to_string()
    )));
    assert!(changes.contains(&EnvChange::Unset("GIO_MODULE_DIR".to_string())));
    assert!(changes.contains(&EnvChange::Unset(
        "KD_APPRUN_ORIG_XDG_DATA_DIRS".to_string()
    )));
    assert!(changes.contains(&EnvChange::Unset("APPDIR".to_string())));
    assert!(changes.contains(&EnvChange::Unset("APPIMAGE".to_string())));
    assert!(
        !changes
            .iter()
            .any(|change| matches!(change, EnvChange::Unset(name) if name == "ARGV0"))
    );
    // Outside an AppImage, nothing changes.
    assert!(
        pre_apprun_changes(&|name: &str| (name == "PATH").then(|| "/usr/bin".to_string()))
            .is_empty()
    );

    let mut with_changes = plan("dev", "/tmp/kd-exec.command", DeleteAt::Launch);
    with_changes.env_changes = changes;
    let text = script_text(&with_changes);
    assert!(text.contains("unset LD_LIBRARY_PATH\n"));
    assert!(text.contains("export XDG_DATA_DIRS='/usr/share'\n"));
    assert!(text.contains("unset APPDIR\n"));
}

#[test]
fn identity_variables_are_the_listed_ones_only() {
    let env = ResolvedEnv::from_pairs([
        ("AWS_PROFILE".to_string(), "prod".to_string()),
        (
            "AWS_SESSION_TOKEN".to_string(),
            "kd-witness-session".to_string(),
        ),
        (
            "CLOUDSDK_CONFIG".to_string(),
            "/home/me/.gcloud".to_string(),
        ),
    ]);
    let vars = identity_vars(&env);
    assert_eq!(
        vars,
        [
            ("AWS_PROFILE".to_string(), "prod".to_string()),
            (
                "CLOUDSDK_CONFIG".to_string(),
                "/home/me/.gcloud".to_string()
            ),
        ]
    );
}

/// What `/bin/sh` prints for `printf %s <quoted>`.
#[cfg(unix)]
fn printed_by_sh(quoted: &[u8]) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    let mut line = b"printf %s ".to_vec();
    line.extend_from_slice(quoted);
    let output = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(OsStr::from_bytes(&line))
        .output()
        .unwrap_or_else(|error| panic!("sh: {error}"));
    assert!(output.status.success());
    output.stdout
}

#[cfg(unix)]
#[test]
fn quoting_keeps_tricky_bytes_as_they_are() {
    let tricky: [&[u8]; 8] = [
        b"$(touch /tmp/kd-pwned)",
        b"`id`",
        b"it's",
        b"''''",
        b"a\\b\\'c",
        b"\xff\xfe raw bytes \x01\x1b[31m",
        "été · 日本".as_bytes(),
        b"--context=x; rm -rf /",
    ];
    for value in tricky {
        let quoted = sh_quote(value).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(printed_by_sh(&quoted), value);
    }
}

#[cfg(unix)]
proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]
    #[test]
    fn any_bytes_but_nul_and_newline_round_trip_through_sh(value in proptest::collection::vec(any::<u8>(), 0..64)) {
        let quoted = sh_quote(&value);
        if value.contains(&0) || value.contains(&b'\n') {
            prop_assert_eq!(quoted.err(), Some(ExecScriptError::InvalidArgument));
        } else {
            let quoted = quoted.unwrap_or_default();
            prop_assert_eq!(printed_by_sh(&quoted), value);
        }
    }
}

/// Runs the script of a plan whose `kubectl` is a fake written by the test: it prints
/// `stderr` and exits with `status`. Returns the output of the script.
#[cfg(unix)]
fn run_with_fake_kubectl(status: i32, stderr: &str, delete_at: DeleteAt) -> (String, bool) {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
    let fake = dir.path().join("fake-kubectl");
    let body = format!("#!/bin/sh\nprintf '%s\\n' '{stderr}' >&2\nexit {status}\n");
    std::fs::write(&fake, body).unwrap_or_else(|error| panic!("{error}"));
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o700))
        .unwrap_or_else(|error| panic!("{error}"));
    let script_path = dir.path().join("kd-exec-test.sh");
    let mut test_plan = plan("dev", &script_path.display().to_string(), delete_at);
    test_plan.kubectl = fake;
    test_plan.path = Some(OsString::from("/usr/bin:/bin"));
    let bytes = script(&test_plan, &texts()).unwrap_or_else(|error| panic!("{error}"));
    std::fs::write(&script_path, bytes).unwrap_or_else(|error| panic!("{error}"));
    let output = std::process::Command::new("/bin/sh")
        .arg(&script_path)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(output.status.code(), Some(status), "{output:?}");
    let leftovers = std::fs::read_dir(dir.path())
        .map(|entries| {
            entries
                .flatten()
                .filter(|entry| entry.file_name() != "fake-kubectl")
                .count()
        })
        .unwrap_or_default();
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    (text, leftovers == 0)
}

#[cfg(unix)]
#[test]
fn the_hint_shows_on_126_127_and_executable_file_not_found_only() {
    let hint = "pas de shell dans ce conteneur";
    for (status, stderr, shows) in [
        (127, "command terminated with exit code 127", true),
        (126, "command terminated with exit code 126", true),
        (
            1,
            "OCI runtime exec failed: exec: \"sh\": executable file not found in $PATH",
            true,
        ),
        (1, "error: unable to upgrade connection: Forbidden", false),
        (0, "", false),
    ] {
        for delete_at in [DeleteAt::Launch, DeleteAt::Exit] {
            let (output, cleaned) = run_with_fake_kubectl(status, stderr, delete_at);
            assert_eq!(output.contains(hint), shows, "{status} {stderr}: {output}");
            assert!(output.contains("Shell dans payments/api-0"), "{output}");
            // The kubectl message reached the terminal live.
            assert!(output.contains(stderr), "{output}");
            assert!(
                cleaned,
                "the script and its log are deleted ({delete_at:?})"
            );
        }
    }
}

fn login_texts() -> LoginScriptTexts {
    LoginScriptTexts {
        header: "Reconnexion : aws sso login --profile dev".to_string(),
        retry: "Une fois connecté, revenez dans l'app et cliquez sur Réessayer".to_string(),
        press_enter: "Appuyez sur Entrée pour fermer".to_string(),
    }
}

fn login_plan(script_path: &str, delete_at: DeleteAt) -> LoginPlan {
    LoginPlan {
        path: Some(OsString::from("/opt/homebrew/bin:/usr/bin:/bin")),
        command: ["aws", "sso", "login", "--profile", "dev"]
            .map(str::to_string)
            .to_vec(),
        script_path: PathBuf::from(script_path),
        delete_at,
    }
}

/// The login script holds the `PATH` of plugins and the login command, nothing else.
#[test]
fn the_login_script_is_the_golden_one() {
    let plan = login_plan("/var/folders/x/T/kd-login-1.command", DeleteAt::Launch);
    let bytes = login_script(&plan, &login_texts()).unwrap_or_else(|error| panic!("{error}"));
    let text = String::from_utf8(bytes).unwrap_or_else(|error| panic!("{error}"));
    let expected = r#"#!/bin/sh
# Kubetaro login script: written for one terminal, deleted after use.
kd_script='/var/folders/x/T/kd-login-1.command'
rm -f -- "$kd_script"
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM
export PATH='/opt/homebrew/bin:/usr/bin:/bin'
printf '%s\n' 'Reconnexion : aws sso login --profile dev'
'aws' 'sso' 'login' '--profile' 'dev'
kd_status=$?
printf '%s\n' 'Une fois connecté, revenez dans l'\''app et cliquez sur Réessayer'
printf '%s ' 'Appuyez sur Entrée pour fermer'
read kd_answer
exit "$kd_status"
"#;
    assert_eq!(text, expected);
    // Linux: deleted at exit.
    let linux = login_plan("/run/user/1000/kd-login-1.sh", DeleteAt::Exit);
    let bytes = login_script(&linux, &login_texts()).unwrap_or_default();
    let text = String::from_utf8_lossy(&bytes);
    assert!(
        text.contains("\ntrap 'rm -f -- \"$kd_script\"' EXIT\n"),
        "{text}"
    );
    assert!(!text.contains("\nrm -f -- \"$kd_script\"\n"), "{text}");
}

#[test]
fn a_login_script_refuses_nul_newline_and_an_empty_command() {
    for bad in ["/usr/bin\n/tmp/x", "/usr/bin\0"] {
        let mut wrong = login_plan("/tmp/kd-login.command", DeleteAt::Launch);
        wrong.path = Some(OsString::from(bad));
        assert_eq!(
            login_script(&wrong, &login_texts()).err(),
            Some(ExecScriptError::InvalidArgument),
            "{bad:?}"
        );
    }
    let mut empty = login_plan("/tmp/kd-login.command", DeleteAt::Launch);
    empty.command.clear();
    assert_eq!(
        login_script(&empty, &login_texts()).err(),
        Some(ExecScriptError::InvalidArgument)
    );
}

/// The script run by `/bin/sh` with a fake `aws` written by the test, first on its
/// `PATH` (never the real one): the fake gets the exact words, the script says to go
/// back to the app, exits with the status of the command and deletes itself.
#[cfg(unix)]
#[test]
fn the_login_script_runs_the_command_found_on_its_path() {
    use std::os::unix::fs::PermissionsExt;
    for delete_at in [DeleteAt::Launch, DeleteAt::Exit] {
        let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap_or_else(|error| panic!("{error}"));
        let fake = bin.join("aws");
        std::fs::write(
            &fake,
            "#!/bin/sh\nprintf 'fake aws got: %s\\n' \"$*\"\nexit 3\n",
        )
        .unwrap_or_else(|error| panic!("{error}"));
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o700))
            .unwrap_or_else(|error| panic!("{error}"));
        let script_path = dir.path().join("kd-login-test.sh");
        let mut plan = login_plan(&script_path.display().to_string(), delete_at);
        plan.path = Some(OsString::from(format!("{}:/usr/bin:/bin", bin.display())));
        let bytes = login_script(&plan, &login_texts()).unwrap_or_else(|error| panic!("{error}"));
        std::fs::write(&script_path, bytes).unwrap_or_else(|error| panic!("{error}"));
        let output = std::process::Command::new("/bin/sh")
            .arg(&script_path)
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap_or_else(|error| panic!("{error}"));
        let text = String::from_utf8_lossy(&output.stdout);
        assert_eq!(output.status.code(), Some(3), "{output:?}");
        assert!(
            text.contains("fake aws got: sso login --profile dev\n"),
            "{text}"
        );
        assert!(
            text.starts_with("Reconnexion : aws sso login --profile dev\n"),
            "{text}"
        );
        assert!(text.contains("cliquez sur Réessayer\n"), "{text}");
        assert!(text.contains("Appuyez sur Entrée pour fermer "), "{text}");
        assert!(
            !script_path.exists(),
            "the script deletes itself ({delete_at:?})"
        );
    }
}

fn drain_texts() -> DrainScriptTexts {
    DrainScriptTexts {
        header: "Drainage du Node worker-1 · contexte prod".to_string(),
        press_enter: "Appuyez sur Entrée pour fermer".to_string(),
    }
}

fn drain_plan(context: &str, script_path: &str, delete_at: DeleteAt) -> DrainPlan {
    DrainPlan {
        kubectl: PathBuf::from("/usr/local/bin/kubectl"),
        kubeconfig: vec![
            PathBuf::from("/Users/me/.kube/config"),
            PathBuf::from("/Users/me/kube configs/prod.yaml"),
        ],
        path: Some(OsString::from("/usr/local/bin:/usr/bin:/bin")),
        identity: vec![("AWS_PROFILE".to_string(), "prod-admin".to_string())],
        env_changes: Vec::new(),
        context: context.to_string(),
        node: "worker-1".to_string(),
        script_path: PathBuf::from(script_path),
        delete_at,
    }
}

/// The drain script: the environment of an exec, then `kubectl drain` with its two
/// options, then it waits for Enter and exits with the status of kubectl.
#[test]
fn the_drain_script_is_the_golden_one() {
    let arn = "arn:aws:eks:eu-west-1:123456789012:cluster/payments";
    let plan = drain_plan(arn, "/var/folders/x/T/kd-drain-1.command", DeleteAt::Launch);
    let bytes = drain_script(&plan, &drain_texts()).unwrap_or_else(|error| panic!("{error}"));
    let text = String::from_utf8(bytes).unwrap_or_else(|error| panic!("{error}"));
    let expected = r#"#!/bin/sh
# Kubetaro drain script: written for one terminal, deleted after use.
kd_script='/var/folders/x/T/kd-drain-1.command'
rm -f -- "$kd_script"
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM
export PATH='/usr/local/bin:/usr/bin:/bin'
export KUBECONFIG='/Users/me/.kube/config:/Users/me/kube configs/prod.yaml'
export AWS_PROFILE='prod-admin'
printf '%s\n' 'Drainage du Node worker-1 · contexte prod'
'/usr/local/bin/kubectl' '--context=arn:aws:eks:eu-west-1:123456789012:cluster/payments' 'drain' 'worker-1' '--ignore-daemonsets' '--delete-emptydir-data'
kd_status=$?
printf '%s ' 'Appuyez sur Entrée pour fermer'
read kd_answer
exit "$kd_status"
"#;
    assert_eq!(text, expected);
    // Linux: deleted at exit.
    let linux = drain_plan(arn, "/run/user/1000/kd-drain-1.sh", DeleteAt::Exit);
    let bytes = drain_script(&linux, &drain_texts()).unwrap_or_default();
    let text = String::from_utf8_lossy(&bytes);
    assert!(
        text.contains("\ntrap 'rm -f -- \"$kd_script\"' EXIT\n"),
        "{text}"
    );
    // The command to copy names the same options.
    assert_eq!(
        drain_copy_line(&plan.kubeconfig, arn, "worker-1")
            .ok()
            .as_deref(),
        Some(
            "KUBECONFIG='/Users/me/.kube/config:/Users/me/kube configs/prod.yaml' kubectl \
             --context=arn:aws:eks:eu-west-1:123456789012:cluster/payments drain worker-1 \
             --ignore-daemonsets --delete-emptydir-data"
        )
    );
}

#[test]
fn a_drain_refuses_a_node_read_as_an_option_nul_and_newline() {
    for (context, node) in [
        ("prod", ""),
        ("prod", "-A"),
        ("prod", "--all"),
        ("prod", "worker\n1"),
        ("prod\0", "worker-1"),
    ] {
        assert_eq!(
            drain_args(context, node).err(),
            Some(ExecScriptError::InvalidArgument),
            "{context:?} {node:?}"
        );
        let mut plan = drain_plan(context, "/tmp/kd-drain.command", DeleteAt::Launch);
        plan.node = node.to_string();
        assert!(drain_script(&plan, &drain_texts()).is_err());
    }
    assert_eq!(
        drain_args("prod", "worker-1").ok(),
        Some(
            [
                "--context=prod",
                "drain",
                "worker-1",
                "--ignore-daemonsets",
                "--delete-emptydir-data"
            ]
            .map(str::to_string)
            .to_vec()
        )
    );
}

/// The drain script run by `/bin/sh` with a fake `kubectl` written by the test (never
/// the real one): the fake gets the exact arguments, the script exits with its status
/// and deletes itself.
#[cfg(unix)]
#[test]
fn the_drain_script_gives_kubectl_its_exact_arguments() {
    use std::os::unix::fs::PermissionsExt;
    for delete_at in [DeleteAt::Launch, DeleteAt::Exit] {
        let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let fake = dir.path().join("fake-kubectl");
        std::fs::write(
            &fake,
            "#!/bin/sh\nfor arg in \"$@\"; do printf '[%s]' \"$arg\"; done\nprintf '\\n'\nexit 4\n",
        )
        .unwrap_or_else(|error| panic!("{error}"));
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o700))
            .unwrap_or_else(|error| panic!("{error}"));
        let script_path = dir.path().join("kd-drain-test.sh");
        let mut plan = drain_plan("it's prod", &script_path.display().to_string(), delete_at);
        plan.kubectl = fake;
        plan.path = Some(OsString::from("/usr/bin:/bin"));
        let bytes = drain_script(&plan, &drain_texts()).unwrap_or_else(|error| panic!("{error}"));
        std::fs::write(&script_path, bytes).unwrap_or_else(|error| panic!("{error}"));
        let output = std::process::Command::new("/bin/sh")
            .arg(&script_path)
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap_or_else(|error| panic!("{error}"));
        let text = String::from_utf8_lossy(&output.stdout);
        assert_eq!(output.status.code(), Some(4), "{output:?}");
        assert!(
            text.contains(
                "[--context=it's prod][drain][worker-1][--ignore-daemonsets][--delete-emptydir-data]\n"
            ),
            "{text}"
        );
        assert!(
            text.starts_with("Drainage du Node worker-1 · contexte prod\n"),
            "{text}"
        );
        assert!(text.contains("Appuyez sur Entrée pour fermer "), "{text}");
        assert!(
            !script_path.exists(),
            "the script deletes itself ({delete_at:?})"
        );
    }
}
