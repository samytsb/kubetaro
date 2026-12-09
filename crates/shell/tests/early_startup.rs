//! A host reads the login-shell environment only in a binary whose `main` calls
//! `cli::early_startup`: otherwise the login shell, which runs the app with
//! `--print-env`, would start a full instance.
//!
//! This binary holds one test only: the "early startup ran" flag is process-wide.

use std::ffi::{OsStr, OsString};
use std::ops::ControlFlow;
use std::path::Path;

use kd_shell::cli;
use kd_shell::login_env::{EnvSource, checked_env_source};
use kd_shell::settings::Platform;

#[test]
fn the_login_shell_is_refused_until_early_startup_ran() {
    let app = Path::new("/opt/kubetaro/bin/kubetaro");
    let shell = Some(OsStr::new("/bin/zsh"));
    assert!(!cli::early_startup_ran());
    assert_eq!(
        checked_env_source(Platform::MacOs, shell, None, app),
        EnvSource::ProcessEnv
    );

    let flow = cli::early_startup(
        [OsString::from("--context=kind-s1")],
        &mut Vec::new(),
        &mut Vec::new(),
    );
    assert!(matches!(flow, ControlFlow::Continue(_)));
    assert!(cli::early_startup_ran());
    assert!(matches!(
        checked_env_source(Platform::MacOs, shell, None, app),
        EnvSource::LoginShell(_)
    ));
    // Still refused inside a login-env read.
    assert_eq!(
        checked_env_source(Platform::Linux, shell, Some(OsStr::new("1")), app),
        EnvSource::ProcessEnv
    );
}
