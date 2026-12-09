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
/// name in [`search_dirs`]. `None` when nothing is found.
pub fn resolve_program(
    command: &str,
    env: &ResolvedEnv,
    extra_path: &[PathBuf],
) -> Option<PathBuf> {
    let as_path = Path::new(command);
    if as_path.components().count() > 1 || as_path.is_absolute() {
        return (as_path.is_absolute() && is_executable(as_path)).then(|| as_path.to_path_buf());
    }
    if command.is_empty() {
        return None;
    }
    search_dirs(env, extra_path)
        .into_iter()
        .map(|dir| dir.join(command))
        .find(|candidate| is_executable(candidate))
}

/// Whether `path` is a file the user may execute.
fn is_executable(path: &Path) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn missing_programs_are_not_found() {
        let env = ResolvedEnv::empty();
        assert_eq!(resolve_program("kd-no-such-plugin", &env, &[]), None);
        assert_eq!(resolve_program("/kd/no/such/plugin", &env, &[]), None);
        assert_eq!(resolve_program("relative/plugin", &env, &[]), None);
        assert_eq!(resolve_program("", &env, &[]), None);
    }
}
