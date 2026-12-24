//! Finding the program of an exec plugin and building the `PATH` it runs with.
//!
//! The PATH is the one of the resolved environment (login shell) followed by the extra
//! directories of the settings; the environment of the app process is never used.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::live::ResolvedEnv;

/// The directories searched for a bare command name, in order: `PATH` of `env`, then
/// `extra_path`. Relative entries are dropped (a plugin never runs from the current
/// directory), and so are entries a `PATH` cannot hold (the `PATH` separator, or a line
/// break, which the scripts of exec and login refuse): one such entry never takes the
/// `PATH` away from every plugin ([`plugin_path_value`]).
pub fn search_dirs(env: &ResolvedEnv, extra_path: &[PathBuf]) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = env
        .expose("PATH")
        .map(|path| std::env::split_paths(path).collect())
        .unwrap_or_default();
    dirs.extend(extra_path.iter().cloned());
    dirs.retain(|dir| {
        dir.is_absolute()
            && std::env::join_paths([dir]).is_ok()
            && !dir.to_string_lossy().contains(['\n', '\r'])
    });
    dirs
}

/// The `PATH` value of the plugin process: [`search_dirs`] joined.
pub fn plugin_path_value(env: &ResolvedEnv, extra_path: &[PathBuf]) -> Option<OsString> {
    std::env::join_paths(search_dirs(env, extra_path)).ok()
}

/// The absolute program for `command`: the command itself when it names a path (the
/// kubeconfig module made it absolute), otherwise the first executable file of that
/// name in [`search_dirs`], with the extension of a program on Windows (`aws.exe`,
/// `gcloud.cmd`). `None` when nothing is found.
pub fn resolve_program(
    command: &str,
    env: &ResolvedEnv,
    extra_path: &[PathBuf],
) -> Option<PathBuf> {
    let as_path = Path::new(command);
    if as_path.components().count() > 1 || as_path.is_absolute() {
        let name = as_path.file_name()?.to_str()?;
        return file_names(name, cfg!(windows))
            .into_iter()
            .map(|name| as_path.with_file_name(name))
            .find(|candidate| candidate.is_absolute() && is_executable(candidate));
    }
    if command.is_empty() {
        return None;
    }
    let names = file_names(command, cfg!(windows));
    search_dirs(env, extra_path)
        .iter()
        .flat_map(|dir| names.iter().map(|name| dir.join(name)))
        .find(|candidate| is_executable(candidate))
}

/// The extensions of the files Windows can start as a program, in the order of `PATHEXT`.
const PROGRAM_EXTENSIONS: [&str; 4] = ["com", "exe", "bat", "cmd"];

/// The files that `command` names in a folder, in order: the one of that name, and on
/// Windows, where a kubeconfig says `aws` for `aws.exe` and `gcloud` for `gcloud.cmd`, the
/// name with each extension of a program. The bare name is no program there: the `gcloud`
/// next to `gcloud.cmd` is a shell script.
fn file_names(command: &str, windows: bool) -> Vec<String> {
    let extension = Path::new(command)
        .extension()
        .map(|extension| extension.to_string_lossy().to_ascii_lowercase());
    let named = extension.is_some_and(|extension| PROGRAM_EXTENSIONS.contains(&&*extension));
    if !windows || named {
        return vec![command.to_string()];
    }
    PROGRAM_EXTENSIONS
        .iter()
        .map(|extension| format!("{command}.{extension}"))
        .collect()
}

/// Whether `path` is a file the user may execute.
fn is_executable(path: &Path) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    let allowed = {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    };
    // On Windows the extension says it (`file_names`).
    #[cfg(not(unix))]
    let allowed = true;
    metadata.is_file() && allowed
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ':' is the `PATH` separator of Unix only.
    #[cfg(unix)]
    #[test]
    fn relative_path_entries_are_dropped() {
        let env = ResolvedEnv::from_pairs([("PATH".to_string(), ".:/usr/bin:bin".to_string())]);
        let dirs = search_dirs(&env, &[PathBuf::from("/opt/extra"), PathBuf::from("rel")]);
        assert_eq!(
            dirs,
            vec![PathBuf::from("/usr/bin"), PathBuf::from("/opt/extra")]
        );
    }

    /// ':' is the `PATH` separator of Unix only.
    #[cfg(unix)]
    #[test]
    fn entries_a_path_cannot_hold_are_dropped_and_the_path_stays() {
        let env = ResolvedEnv::from_pairs([("PATH".to_string(), "/usr/bin".to_string())]);
        let extra = [
            PathBuf::from("/opt/a:b"),
            PathBuf::from("/opt/line\nbreak"),
            PathBuf::from("/opt/carriage\rreturn"),
            PathBuf::from("/opt/extra"),
        ];
        assert_eq!(
            search_dirs(&env, &extra),
            vec![PathBuf::from("/usr/bin"), PathBuf::from("/opt/extra")]
        );
        assert_eq!(
            plugin_path_value(&env, &extra),
            Some(OsString::from("/usr/bin:/opt/extra"))
        );
    }

    #[test]
    fn windows_programs_are_found_without_their_extension() {
        assert_eq!(file_names("aws", false), ["aws"]);
        assert_eq!(
            file_names("aws", true),
            ["aws.com", "aws.exe", "aws.bat", "aws.cmd"]
        );
        assert_eq!(file_names("kubectl.EXE", true), ["kubectl.EXE"]);
        // A version is no extension of a program.
        assert_eq!(file_names("kubelogin-v1.2", true)[1], "kubelogin-v1.2.exe");
    }

    /// The files a Google Cloud SDK puts side by side.
    #[test]
    fn a_command_is_the_file_this_system_can_start() {
        let folder = tempfile::tempdir().expect("a folder");
        for name in ["gcloud", "gcloud.cmd"] {
            let path = folder.path().join(name);
            std::fs::write(&path, "").expect("a file");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))
                    .expect("a mode");
            }
        }
        let expected = folder.path().join(if cfg!(windows) {
            "gcloud.cmd"
        } else {
            "gcloud"
        });
        let extra = [folder.path().to_path_buf()];
        let found = resolve_program("gcloud", &ResolvedEnv::empty(), &extra);
        assert_eq!(found.as_deref(), Some(expected.as_path()));
        let path = folder.path().join("gcloud");
        let path = path.to_str().expect("a UTF-8 path");
        let found = resolve_program(path, &ResolvedEnv::empty(), &[]);
        assert_eq!(found.as_deref(), Some(expected.as_path()));
    }

    #[test]
    fn missing_programs_are_not_found() {
        let env = ResolvedEnv::empty();
        assert_eq!(resolve_program("kd-no-such-plugin", &env, &[]), None);
        assert_eq!(resolve_program("/kd/no/such/plugin", &env, &[]), None);
        assert_eq!(resolve_program("relative/plugin", &env, &[]), None);
        assert_eq!(resolve_program("", &env, &[]), None);
    }
}
