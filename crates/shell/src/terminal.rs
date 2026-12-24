//! The system terminal of "exec": which terminal opens the exec
//! script, how it is started, and the clipboard fallback.
//!
//! The live host never starts a process for exec directly: it asks a
//! [`TerminalLauncher`]. [`SystemLauncher`] is the real one; tests give their own, so
//! that no test ever opens a window or runs kubectl.
//!
//! # Which terminal ([`terminal_candidates`])
//!
//! - The settings template (`terminal_command = "open -a iTerm {script}"`) when set,
//!   alone: the user chose it.
//! - macOS: `open -a Terminal <script>.command` (no Apple Event needed).
//!   iTerm2 comes from the template.
//! - Linux: `$TERMINAL -e sh <script>`, then `x-terminal-emulator`, `gnome-terminal`,
//!   `konsole`, `alacritty`, `kitty`, `wezterm`, each with its own way to run a command.
//! - Windows: `wt.exe`, then PowerShell, running kubectl directly (no script). Each `;`
//!   is written `\;` for `wt.exe` (it would start a new tab), and PowerShell gets its
//!   line as `-EncodedCommand`, every single quote (also the typographic ones) doubled.
//!   The exec also refuses values outside a safe set of characters on Windows
//!   (`exec_run`).
//!
//! The first candidate that starts wins. When none starts, the command goes to the
//! clipboard ([`TerminalLauncher::copy_to_clipboard`]) and the UI says so.

use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

use crate::settings::{Platform, SCRIPT_PLACEHOLDER};

/// One way to open a terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchCommand {
    /// The terminal, as the UI names it (`Terminal`, `gnome-terminal`, the template).
    pub label: String,
    /// The program (absolute when it was found on the PATH).
    pub program: PathBuf,
    /// Its arguments.
    pub args: Vec<OsString>,
    /// Variables to set in its environment (the environment from before AppRun).
    pub env_set: Vec<(String, String)>,
    /// Variables to remove from its environment.
    pub env_remove: Vec<String>,
    /// Whether the program exits once the terminal is open (`open`, `wt.exe`): its exit
    /// code then tells whether it worked. A terminal emulator keeps running.
    pub exits_quickly: bool,
}

/// What starting a terminal gave.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchResult {
    /// The terminal is open.
    Started,
    /// The program does not exist: try the next one.
    NotFound,
    /// The program started and failed.
    Failed {
        /// Its exit code, if it exited.
        exit_code: Option<i32>,
    },
}

/// Opens terminals and writes the clipboard. Implemented by [`SystemLauncher`]; tests
/// give a recording one.
pub trait TerminalLauncher: Send + Sync {
    /// Starts `command`; returns once the terminal is open or the start failed.
    fn launch(&self, command: &LaunchCommand) -> LaunchResult;

    /// Puts `text` on the clipboard; `false` when no clipboard tool worked.
    fn copy_to_clipboard(&self, text: &str) -> bool;
}

/// A shared launcher, for [`crate::live::LiveConfig`].
#[derive(Clone)]
pub struct LauncherHandle(pub std::sync::Arc<dyn TerminalLauncher>);

impl LauncherHandle {
    /// The real launcher.
    pub fn system() -> Self {
        LauncherHandle(std::sync::Arc::new(SystemLauncher))
    }
}

impl Default for LauncherHandle {
    fn default() -> Self {
        LauncherHandle::system()
    }
}

impl std::fmt::Debug for LauncherHandle {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("LauncherHandle")
    }
}

/// How the exec of the live host runs: the launcher, where the script goes, and the
/// platform rules.
#[derive(Debug, Clone)]
pub struct ExecConfig {
    /// Opens the terminal and writes the clipboard.
    pub launcher: LauncherHandle,
    /// The folder of the exec script; `None` uses the platform folder (`$TMPDIR` on
    /// macOS, `$XDG_RUNTIME_DIR` on Linux, read from the resolved environment).
    pub script_dir: Option<PathBuf>,
    /// Which platform rules apply (the terminals, the script suffix, when it deletes
    /// itself).
    pub platform: Platform,
}

impl Default for ExecConfig {
    fn default() -> Self {
        ExecConfig {
            launcher: LauncherHandle::system(),
            script_dir: None,
            platform: Platform::current(),
        }
    }
}

/// Where a command runs: the script of macOS and Linux, or the kubectl command line of
/// Windows.
#[derive(Debug, Clone, Copy)]
pub enum LaunchTarget<'a> {
    /// The exec script.
    Script(&'a Path),
    /// kubectl and its arguments (Windows).
    Argv(&'a [OsString]),
}

/// The terminals to try, in order, for `target` on `platform`. `template` is the
/// settings template (with `{script}`); `env` reads the resolved environment
/// (`TERMINAL`); `find` gives the absolute path of a program on the resolved PATH.
pub fn terminal_candidates(
    platform: Platform,
    target: LaunchTarget<'_>,
    template: Option<&str>,
    env: &dyn Fn(&str) -> Option<String>,
    find: &dyn Fn(&str) -> Option<PathBuf>,
) -> Vec<LaunchCommand> {
    if let Some(template) = template
        && let Some(command) = from_template(template, target, find)
    {
        return vec![command];
    }
    let program = |name: &str| find(name).unwrap_or_else(|| PathBuf::from(name));
    match (platform, target) {
        (Platform::MacOs, LaunchTarget::Script(script)) => vec![LaunchCommand {
            label: "Terminal".to_string(),
            program: PathBuf::from("/usr/bin/open"),
            args: vec!["-a".into(), "Terminal".into(), script.into()],
            env_set: Vec::new(),
            env_remove: Vec::new(),
            exits_quickly: true,
        }],
        (Platform::Linux, LaunchTarget::Script(script)) => {
            let sh = |before: &[&str]| -> Vec<OsString> {
                let mut args: Vec<OsString> = before.iter().map(OsString::from).collect();
                args.push("sh".into());
                args.push(script.into());
                args
            };
            let mut candidates = Vec::new();
            if let Some(terminal) = env("TERMINAL").filter(|value| !value.trim().is_empty()) {
                let mut words = terminal.split_ascii_whitespace();
                if let Some(first) = words.next() {
                    let mut args: Vec<OsString> = words.map(OsString::from).collect();
                    args.extend(sh(&["-e"]));
                    candidates.push(terminal_command(first, program(first), args));
                }
            }
            let known: [(&str, &[&str]); 6] = [
                ("x-terminal-emulator", &["-e"]),
                ("gnome-terminal", &["--"]),
                ("konsole", &["-e"]),
                ("alacritty", &["-e"]),
                ("kitty", &[]),
                ("wezterm", &["start", "--"]),
            ];
            for (name, before) in known {
                candidates.push(terminal_command(name, program(name), sh(before)));
            }
            candidates
        }
        (Platform::Windows, LaunchTarget::Argv(argv)) => {
            let mut wt_args: Vec<OsString> = vec!["--".into()];
            wt_args.extend(argv.iter().map(wt_escape));
            let mut wt = terminal_command("wt.exe", program("wt.exe"), wt_args);
            wt.exits_quickly = true;
            let powershell = terminal_command(
                "PowerShell",
                program("powershell.exe"),
                vec![
                    "-NoExit".into(),
                    "-EncodedCommand".into(),
                    encode_powershell(&powershell_line(argv)).into(),
                ],
            );
            vec![wt, powershell]
        }
        // A script on Windows, or kubectl arguments elsewhere: nothing fits.
        _ => Vec::new(),
    }
}

/// A terminal emulator that keeps running.
fn terminal_command(label: &str, program: PathBuf, args: Vec<OsString>) -> LaunchCommand {
    LaunchCommand {
        label: label.to_string(),
        program,
        args,
        env_set: Vec::new(),
        env_remove: Vec::new(),
        exits_quickly: false,
    }
}

/// The settings template: its words, `{script}` replaced by the script path (one
/// argument, whatever it holds). `None` without a script or without a program.
fn from_template(
    template: &str,
    target: LaunchTarget<'_>,
    find: &dyn Fn(&str) -> Option<PathBuf>,
) -> Option<LaunchCommand> {
    let LaunchTarget::Script(script) = target else {
        return None;
    };
    let mut words = template.split_ascii_whitespace();
    let first = words.next()?;
    let args: Vec<OsString> = words
        .map(|word| {
            if word == SCRIPT_PLACEHOLDER {
                script.as_os_str().to_os_string()
            } else {
                OsString::from(word.replace(SCRIPT_PLACEHOLDER, &script.to_string_lossy()))
            }
        })
        .collect();
    let program = if Path::new(first).is_absolute() {
        PathBuf::from(first)
    } else {
        find(first).unwrap_or_else(|| PathBuf::from(first))
    };
    Some(LaunchCommand {
        label: template.to_string(),
        program,
        args,
        env_set: Vec::new(),
        env_remove: Vec::new(),
        exits_quickly: first == "open",
    })
}

/// The characters PowerShell reads as a single quote: `'` and the four typographic
/// ones (U+2018, U+2019, U+201A, U+201B).
const POWERSHELL_SINGLE_QUOTES: [char; 5] = ['\'', '\u{2018}', '\u{2019}', '\u{201A}', '\u{201B}'];

/// A PowerShell single-quoted string: every character PowerShell reads as a single
/// quote is doubled, so nothing can end the string early. Inside single quotes `$`, `;`
/// and `` ` `` are plain characters.
fn powershell_quote(value: &str) -> String {
    let mut quoted = String::with_capacity(value.len() + 2);
    quoted.push('\'');
    for character in value.chars() {
        if POWERSHELL_SINGLE_QUOTES.contains(&character) {
            quoted.push(character);
        }
        quoted.push(character);
    }
    quoted.push('\'');
    quoted
}

/// The PowerShell line that runs `argv`: `& 'program' 'arg' …`.
fn powershell_line(argv: &[OsString]) -> String {
    let words: Vec<String> = argv
        .iter()
        .map(|word| powershell_quote(&word.to_string_lossy()))
        .collect();
    format!("& {}", words.join(" "))
}

/// The `-EncodedCommand` form of a PowerShell line: base64 of its UTF-16LE bytes. The
/// line never goes through the Windows command-line parser, so no quote of the command
/// line can be broken out of.
fn encode_powershell(line: &str) -> String {
    let bytes: Vec<u8> = line.encode_utf16().flat_map(u16::to_le_bytes).collect();
    STANDARD.encode(bytes)
}

/// One argument for `wt.exe`, which splits its command line on `;` into new tabs (even
/// inside an argument) unless the `;` is written `\;`.
fn wt_escape(word: &OsString) -> OsString {
    let text = word.to_string_lossy();
    if text.contains(';') {
        OsString::from(text.replace(';', "\\;"))
    } else {
        word.clone()
    }
}

/// A launcher that never opens a terminal nor writes the clipboard: every exec ends
/// with [`kd_api::Event::ExecCopied`] and `copied: false` (UI tests, the testkit).
#[derive(Debug, Clone, Copy, Default)]
pub struct NoTerminal;

impl TerminalLauncher for NoTerminal {
    fn launch(&self, _command: &LaunchCommand) -> LaunchResult {
        LaunchResult::NotFound
    }

    fn copy_to_clipboard(&self, _text: &str) -> bool {
        false
    }
}

/// How long a program that exits quickly (`open`) may take.
const QUICK_EXIT_WAIT: Duration = Duration::from_secs(5);

/// How long a terminal emulator is watched for an immediate failure.
const EARLY_FAILURE_WAIT: Duration = Duration::from_millis(800);

/// The real launcher: starts processes and writes the system clipboard.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemLauncher;

impl TerminalLauncher for SystemLauncher {
    fn launch(&self, command: &LaunchCommand) -> LaunchResult {
        let mut process = Command::new(&command.program);
        process.args(&command.args);
        for name in &command.env_remove {
            process.env_remove(name);
        }
        for (name, value) in &command.env_set {
            process.env(name, value);
        }
        #[cfg(unix)]
        {
            // Its own process group: the terminal outlives a signal sent to the app.
            use std::os::unix::process::CommandExt;
            process
                .process_group(0)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
        }
        #[cfg(windows)]
        {
            // PowerShell is its own terminal: a console window of its own, which it reads and
            // writes (streams given here would take their place).
            use std::os::windows::process::CommandExt;
            const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
            process.creation_flags(CREATE_NEW_CONSOLE);
        }
        let mut child = match process.spawn() {
            Ok(child) => child,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return LaunchResult::NotFound;
            }
            Err(_) => return LaunchResult::Failed { exit_code: None },
        };
        let wait = if command.exits_quickly {
            QUICK_EXIT_WAIT
        } else {
            EARLY_FAILURE_WAIT
        };
        let deadline = Instant::now() + wait;
        loop {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => return LaunchResult::Started,
                Ok(Some(status)) => {
                    return LaunchResult::Failed {
                        exit_code: status.code(),
                    };
                }
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Ok(None) => {
                    // Still running: the terminal is open. A thread reaps it later.
                    let _ = std::thread::Builder::new()
                        .name("kd-terminal".to_string())
                        .spawn(move || {
                            let _ = child.wait();
                        });
                    return LaunchResult::Started;
                }
                Err(_) => return LaunchResult::Failed { exit_code: None },
            }
        }
    }

    fn copy_to_clipboard(&self, text: &str) -> bool {
        clipboard_tools(Platform::current())
            .iter()
            .any(|(program, args)| pipe_into(program, args, text))
    }
}

/// The clipboard tools of a platform, in order.
pub fn clipboard_tools(platform: Platform) -> Vec<(&'static str, &'static [&'static str])> {
    match platform {
        Platform::MacOs => vec![("pbcopy", &[])],
        Platform::Linux => vec![
            ("wl-copy", &[]),
            ("xclip", &["-selection", "clipboard"]),
            ("xsel", &["--clipboard", "--input"]),
        ],
        Platform::Windows => vec![("clip.exe", &[])],
    }
}

/// Runs `program args` with `text` on its standard input; whether it succeeded.
fn pipe_into(program: &str, args: &[&str], text: &str) -> bool {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        // No console window for the time of a copy.
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let Ok(mut child) = command.spawn() else {
        return false;
    };
    let written = child
        .stdin
        .take()
        .is_some_and(|mut stdin| stdin.write_all(text.as_bytes()).is_ok());
    written && child.wait().is_ok_and(|status| status.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none(_: &str) -> Option<String> {
        None
    }

    fn found(name: &str) -> Option<PathBuf> {
        Some(PathBuf::from(format!("/usr/bin/{name}")))
    }

    #[test]
    fn macos_opens_terminal_on_the_command_file() {
        let script = Path::new("/var/folders/T/kd-exec-1.command");
        let candidates = terminal_candidates(
            Platform::MacOs,
            LaunchTarget::Script(script),
            None,
            &none,
            &found,
        );
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].program, PathBuf::from("/usr/bin/open"));
        assert_eq!(
            candidates[0].args,
            ["-a", "Terminal", "/var/folders/T/kd-exec-1.command"].map(OsString::from)
        );
        assert!(candidates[0].exits_quickly);
    }

    #[test]
    fn the_template_wins_and_keeps_the_script_as_one_argument() {
        let script = Path::new("/tmp/my dir/kd-exec.command");
        let candidates = terminal_candidates(
            Platform::MacOs,
            LaunchTarget::Script(script),
            Some("open -a iTerm {script}"),
            &none,
            &found,
        );
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].program, PathBuf::from("/usr/bin/open"));
        assert_eq!(
            candidates[0].args,
            ["-a", "iTerm", "/tmp/my dir/kd-exec.command"].map(OsString::from)
        );
        assert_eq!(candidates[0].label, "open -a iTerm {script}");
    }

    #[test]
    fn linux_tries_terminal_then_the_known_emulators() {
        let script = Path::new("/run/user/1000/kd-exec-1.sh");
        let env = |name: &str| (name == "TERMINAL").then(|| "foot --app-id kd".to_string());
        let candidates = terminal_candidates(
            Platform::Linux,
            LaunchTarget::Script(script),
            None,
            &env,
            &found,
        );
        let labels: Vec<&str> = candidates.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "foot",
                "x-terminal-emulator",
                "gnome-terminal",
                "konsole",
                "alacritty",
                "kitty",
                "wezterm"
            ]
        );
        let args = |index: usize| -> Vec<String> {
            candidates[index]
                .args
                .iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect()
        };
        let path = "/run/user/1000/kd-exec-1.sh";
        assert_eq!(args(0), ["--app-id", "kd", "-e", "sh", path]);
        assert_eq!(args(2), ["--", "sh", path]);
        assert_eq!(args(5), ["sh", path]);
        assert_eq!(args(6), ["start", "--", "sh", path]);
        assert_eq!(
            candidates[1].program,
            PathBuf::from("/usr/bin/x-terminal-emulator")
        );
        // Without $TERMINAL, x-terminal-emulator comes first.
        let without = terminal_candidates(
            Platform::Linux,
            LaunchTarget::Script(script),
            None,
            &none,
            &found,
        );
        assert_eq!(without[0].label, "x-terminal-emulator");
    }

    #[test]
    fn windows_runs_kubectl_in_wt_then_powershell() {
        let argv: Vec<OsString> = ["C:\\bin\\kubectl.exe", "--context=it's", "exec"]
            .map(OsString::from)
            .to_vec();
        let candidates = terminal_candidates(
            Platform::Windows,
            LaunchTarget::Argv(&argv),
            None,
            &none,
            &found,
        );
        assert_eq!(candidates[0].label, "wt.exe");
        assert_eq!(candidates[0].args[0], OsString::from("--"));
        assert_eq!(candidates[1].label, "PowerShell");
        assert_eq!(candidates[1].args[1], OsString::from("-EncodedCommand"));
        assert_eq!(
            decode_powershell(&candidates[1].args[2]),
            "& 'C:\\bin\\kubectl.exe' '--context=it''s' 'exec'"
        );
    }

    /// The line behind `-EncodedCommand`.
    fn decode_powershell(encoded: &OsString) -> String {
        let bytes = STANDARD
            .decode(encoded.to_string_lossy().as_bytes())
            .unwrap_or_else(|error| panic!("{error}"));
        let (pairs, _) = bytes.as_chunks::<2>();
        let units: Vec<u16> = pairs.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
        String::from_utf16(&units).unwrap_or_else(|error| panic!("{error}"))
    }

    #[test]
    fn windows_quoting_cannot_be_broken_out_of() {
        let argv: Vec<OsString> = [
            "C:\\bin\\kubectl.exe",
            "--context=x\u{2019}; calc; \u{2019}",
            "--context=a;calc.exe",
            "--context=`$(calc)`",
            "--context=\u{2018}\u{201A}\u{201B}'",
        ]
        .map(OsString::from)
        .to_vec();
        let candidates = terminal_candidates(
            Platform::Windows,
            LaunchTarget::Argv(&argv),
            None,
            &none,
            &found,
        );
        // wt.exe: every `;` escaped, so no second tab.
        let wt: Vec<String> = candidates[0]
            .args
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            wt,
            [
                "--",
                "C:\\bin\\kubectl.exe",
                "--context=x\u{2019}\\; calc\\; \u{2019}",
                "--context=a\\;calc.exe",
                "--context=`$(calc)`",
                "--context=\u{2018}\u{201A}\u{201B}'",
            ]
        );
        // PowerShell: every single quote doubled; `;`, `$` and `` ` `` stay plain text.
        let expected = [
            "&",
            "'C:\\bin\\kubectl.exe'",
            "'--context=x\u{2019}\u{2019}; calc; \u{2019}\u{2019}'",
            "'--context=a;calc.exe'",
            "'--context=`$(calc)`'",
            "'--context=\u{2018}\u{2018}\u{201A}\u{201A}\u{201B}\u{201B}'''",
        ]
        .join(" ");
        assert_eq!(decode_powershell(&candidates[1].args[2]), expected);
    }

    #[test]
    fn every_platform_has_a_clipboard_tool() {
        assert_eq!(clipboard_tools(Platform::MacOs)[0].0, "pbcopy");
        assert_eq!(clipboard_tools(Platform::Linux)[0].0, "wl-copy");
        assert_eq!(clipboard_tools(Platform::Windows)[0].0, "clip.exe");
    }
}
