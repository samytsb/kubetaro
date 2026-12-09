//! "Ajouter un dossier…" (`auth.plugin_not_found`): the folder added in the app, its
//! refusals and its place in the search order, and the live host that learns it while
//! it waits after the failure. The plugin is the fake plugin of the live tests, moved
//! out of the `PATH` of the configuration into a folder of the temp folder.
//!
//! - [`LiveConfig::add_plugin_folder`] refuses what is not an existing folder that
//!   `preferences.toml` can keep, and one more than the cap; it remembers the others
//!   once, in their order.
//! - A folder added in the app is searched after the `PATH` and the `extra_path` of the
//!   settings: it never shadows a program found earlier.
//! - Live: not found → the folder is added → the approval asks for the program found
//!   there, and nothing ran before it is approved; a relaunch reads the folder again.
//! - Live, during a session whose plugin is no longer found when its credentials are
//!   refreshed: the folder added ends the session, and the next attempt asks the
//!   approval for the program found there before it runs.
//! - A folder whose path holds the `PATH` separator or a line break is refused: it would
//!   break the `PATH` of every plugin and script.

use std::path::{Path, PathBuf};
use std::time::Duration;

use kd_api::codes::param;
use kd_api::connection::ConnectionState;
use kd_api::{Code, ConnectionCommand};
use kd_core::live::ResolvedEnv;

use super::tests::{Fixture, STEP, plugin_credential, pods_cluster, start_live, wait_live};
use crate::live::{LiveConfig, LiveHost};
use crate::settings::{MAX_PLUGIN_FOLDERS, PreferencesWriter, load_preferences};

/// Writes the executable `/bin/sh` script `body` as `folder/name`.
fn write_program(folder: &Path, name: &str, body: &str) {
    std::fs::create_dir_all(folder).expect("program folder");
    let program = folder.join(name);
    std::fs::write(&program, format!("#!/bin/sh\n{body}")).expect("program script");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755))
            .expect("program mode");
    }
}

/// The folder of `path` as the command carries it.
fn command_path(path: &Path) -> String {
    path.display().to_string()
}

/// The code and the `path` parameter of a refusal.
fn refusal(result: Result<(), (Code, kd_api::Params)>) -> (Code, String) {
    let (code, params) = result.expect_err("refused");
    let path = params
        .get(param::PATH)
        .cloned()
        .expect("the path parameter");
    (code, path)
}

/// Whether the connection shows the failure of a plugin not found.
fn plugin_not_found(host: &LiveHost) -> bool {
    matches!(
        &host.connection().state,
        ConnectionState::Failed { failure } if failure.code == Code::AuthPluginNotFound
    )
}

#[test]
fn a_plugin_folder_is_refused_unless_it_is_a_folder_and_kept_once_up_to_the_cap() {
    let fixture = Fixture::new();
    let preferences = fixture.root().join("config").join("preferences.toml");
    let mut config = fixture.config(None);
    config.preferences = Some(PreferencesWriter::new(preferences.clone()));
    let file = fixture.root().join("a-file");
    std::fs::write(&file, "not a folder").expect("file");
    let tools = fixture.root().join("tools");
    std::fs::create_dir_all(&tools).expect("tools folder");

    // Existing folders whose name holds the `PATH` separator or a line break.
    let colon = fixture.root().join("a:b");
    let newline = fixture.root().join("a\nb");
    for folder in [&colon, &newline] {
        std::fs::create_dir_all(folder).expect("odd folder");
    }

    // Refused, nothing written: relative, a file, missing, a NUL byte, ':' or a line
    // break in the path.
    for (path, shown) in [
        (PathBuf::from("tools"), "tools".to_string()),
        (file.clone(), command_path(&file)),
        (
            fixture.root().join("missing"),
            command_path(&fixture.root().join("missing")),
        ),
        (PathBuf::from("/kd\0folder"), "/kd\0folder".to_string()),
        (colon.clone(), command_path(&colon)),
        (newline.clone(), command_path(&newline)),
    ] {
        let (code, param) = refusal(config.add_plugin_folder(&path));
        assert_eq!(code, Code::AuthPluginFolderInvalid, "{path:?}");
        assert_eq!(param, shown);
    }
    assert!(load_preferences(&preferences).plugin_folders.is_empty());
    assert!(config.plugin_folders().is_empty());

    // Accepted: remembered (written before the call returns), searched after the PATH.
    config.add_plugin_folder(&tools).expect("added");
    assert_eq!(
        load_preferences(&preferences).plugin_folders,
        vec![tools.clone()]
    );
    assert!(
        config.added_plugin_folders.is_empty(),
        "the writer keeps it"
    );
    assert_eq!(config.plugin_extra_path(), vec![tools.clone()]);
    // Again: nothing changes.
    let written = std::fs::read(&preferences).expect("preferences written");
    config.add_plugin_folder(&tools).expect("searched already");
    assert_eq!(std::fs::read(&preferences).expect("preferences"), written);

    // Up to the cap, in their order; one more is refused.
    let mut expected = vec![tools.clone()];
    for index in 1..MAX_PLUGIN_FOLDERS {
        let folder = fixture.root().join(format!("folder-{index:02}"));
        std::fs::create_dir_all(&folder).expect("folder");
        config.add_plugin_folder(&folder).expect("under the cap");
        expected.push(folder);
    }
    assert_eq!(load_preferences(&preferences).plugin_folders, expected);
    let one_more = fixture.root().join("one-more");
    std::fs::create_dir_all(&one_more).expect("folder");
    let (code, param) = refusal(config.add_plugin_folder(&one_more));
    assert_eq!(code, Code::AuthPluginTooManyFolders);
    assert_eq!(param, command_path(&one_more));
    assert_eq!(load_preferences(&preferences).plugin_folders, expected);
    // A folder of the settings is searched already: not one more.
    config.settings.extra_path = vec![one_more.clone()];
    config
        .add_plugin_folder(&one_more)
        .expect("searched already");
    assert_eq!(load_preferences(&preferences).plugin_folders, expected);

    // Without a preferences writer (`kd`): for this run only.
    let mut run_only = fixture.config(None);
    run_only.add_plugin_folder(&tools).expect("added");
    assert_eq!(run_only.added_plugin_folders, vec![tools.clone()]);
    assert_eq!(run_only.plugin_extra_path(), vec![tools]);
}

#[test]
fn an_added_folder_never_shadows_an_earlier_program() {
    let fixture = Fixture::new();
    let shell_path = fixture.root().join("shell-path");
    let extra = fixture.root().join("extra");
    let added = fixture.root().join("added");
    for folder in [&shell_path, &extra, &added] {
        write_program(folder, "kd-order-probe", "exit 0\n");
    }
    let mut config: LiveConfig = fixture.config(None);
    config.settings.extra_path = vec![extra.clone()];
    config.add_plugin_folder(&added).expect("added");
    let search = config.plugin_extra_path();
    assert_eq!(search, vec![extra.clone(), added.clone()]);

    let env = ResolvedEnv::from_pairs([("PATH".to_string(), command_path(&shell_path))]);
    let resolve = || kd_core::auth::resolve_program("kd-order-probe", &env, &search);
    assert_eq!(resolve(), Some(shell_path.join("kd-order-probe")));
    std::fs::remove_file(shell_path.join("kd-order-probe")).expect("removed");
    assert_eq!(resolve(), Some(extra.join("kd-order-probe")));
    std::fs::remove_file(extra.join("kd-order-probe")).expect("removed");
    assert_eq!(resolve(), Some(added.join("kd-order-probe")));
}

#[test]
fn a_plugin_found_in_an_added_folder_still_needs_the_approval() {
    let fixture = Fixture::new();
    // The plugin is not in the PATH of the configuration: only in `tools`, where it
    // leaves a mark when it runs (shell builtins only: its PATH holds no system folder).
    std::fs::remove_file(fixture.bin_dir().join("kd-fake-plugin")).expect("plugin moved");
    let tools = fixture.root().join("tools");
    let ran = fixture.root().join("plugin-ran");
    write_program(
        &tools,
        "kd-fake-plugin",
        &format!(
            ": > '{ran}'\necho '{credential}'\n",
            ran = ran.display(),
            credential = plugin_credential()
        ),
    );
    let preferences = fixture.root().join("config").join("preferences.toml");
    let mut config = fixture.config(None);
    config.preferences = Some(PreferencesWriter::new(preferences.clone()));
    let server = pods_cluster("dev", &[]);
    let host = start_live(config.clone(), &server);

    assert!(
        host.wait_for(STEP, |status| matches!(
            &status.connection.state,
            ConnectionState::Failed { failure } if failure.code == Code::AuthPluginNotFound
        )),
        "no plugin-not-found failure: {:?}",
        host.connection()
    );
    assert!(host.connection().approval.is_none());

    // A path that is not a folder changes nothing.
    host.answer(ConnectionCommand::AddPluginFolder {
        path: command_path(&fixture.root().join("missing")),
    })
    .expect("answer sent");
    assert!(
        !host.wait_for(Duration::from_millis(300), |status| status
            .connection
            .approval
            .is_some()),
        "no approval for a missing folder"
    );
    assert!(plugin_not_found(&host));

    // "Ajouter un dossier…": the UI remembers the folder, then tells the host.
    config.add_plugin_folder(&tools).expect("folder added");
    assert_eq!(
        load_preferences(&preferences).plugin_folders,
        vec![tools.clone()]
    );
    host.answer(ConnectionCommand::AddPluginFolder {
        path: command_path(&tools),
    })
    .expect("answer sent");

    assert!(
        host.wait_for(STEP, |status| status.connection.approval.is_some()),
        "no approval asked: {:?}",
        host.connection()
    );
    let request = host.connection().approval.expect("approval request");
    assert_eq!(request.plugin, "kd-fake-plugin");
    assert_eq!(
        PathBuf::from(&request.program),
        tools.join("kd-fake-plugin")
    );
    assert!(matches!(
        host.connection().state,
        ConnectionState::AwaitingApproval { .. }
    ));
    assert!(!ran.exists(), "nothing ran before the approval");
    assert!(server.requests().is_empty(), "nothing was sent");

    host.answer(ConnectionCommand::ApprovePlugin {
        fingerprint: request.fingerprint,
    })
    .expect("answer sent");
    wait_live(&host, |_| true);
    assert!(ran.exists(), "the approved plugin ran");
    host.shutdown().expect("host stops");

    // A relaunch (after a core panic, or the next launch) reads the folder again.
    let mut relaunch = fixture.config(None);
    relaunch.preferences = Some(PreferencesWriter::new(preferences.clone()));
    assert_eq!(relaunch.plugin_extra_path(), vec![tools.clone()]);
    let server = pods_cluster("dev", &[]);
    let host = start_live(relaunch, &server);
    assert!(
        host.wait_for(STEP, |status| status.connection.approval.is_some()
            || status.connection.state == ConnectionState::Connected),
        "the plugin is not found again: {:?}",
        host.connection()
    );
    if let Some(request) = host.connection().approval {
        assert_eq!(
            PathBuf::from(&request.program),
            tools.join("kd-fake-plugin")
        );
        host.answer(ConnectionCommand::ApprovePlugin {
            fingerprint: request.fingerprint,
        })
        .expect("answer sent");
    }
    wait_live(&host, |_| true);
    host.shutdown().expect("host stops");
}

#[test]
fn a_folder_added_after_a_refresh_lost_the_plugin_asks_its_approval_first() {
    let fixture = Fixture::new();
    // The copy in `tools` leaves a mark when it runs (shell builtins only).
    let tools = fixture.root().join("tools");
    let ran = fixture.root().join("plugin-ran");
    write_program(
        &tools,
        "kd-fake-plugin",
        &format!(
            ": > '{ran}'\necho '{credential}'\n",
            ran = ran.display(),
            credential = plugin_credential()
        ),
    );
    let server = pods_cluster("dev", &[]);
    let host = start_live(fixture.config(None), &server);
    assert!(
        host.wait_for(STEP, |status| status.connection.approval.is_some()),
        "no approval asked: {:?}",
        host.connection()
    );
    let request = host.connection().approval.expect("approval request");
    assert_eq!(
        PathBuf::from(&request.program),
        fixture.bin_dir().join("kd-fake-plugin")
    );
    host.answer(ConnectionCommand::ApprovePlugin {
        fingerprint: request.fingerprint,
    })
    .expect("answer sent");
    wait_live(&host, |_| true);

    // The plugin is gone; a refresh of the running session does not find it.
    std::fs::remove_file(fixture.bin_dir().join("kd-fake-plugin")).expect("plugin moved");
    host.answer(ConnectionCommand::Retry).expect("answer sent");
    assert!(
        host.wait_for(STEP, |status| matches!(
            &status.connection.state,
            ConnectionState::Failed { failure } if failure.code == Code::AuthPluginNotFound
        )),
        "no plugin-not-found failure: {:?}",
        host.connection()
    );

    // "Ajouter un dossier…": the session ends and the approval asks for the program
    // found in the folder before it runs.
    host.answer(ConnectionCommand::AddPluginFolder {
        path: command_path(&tools),
    })
    .expect("answer sent");
    assert!(
        host.wait_for(STEP, |status| status.connection.approval.is_some()),
        "no approval asked: {:?}",
        host.connection()
    );
    let request = host.connection().approval.expect("approval request");
    assert_eq!(
        PathBuf::from(&request.program),
        tools.join("kd-fake-plugin")
    );
    assert!(matches!(
        host.connection().state,
        ConnectionState::AwaitingApproval { .. }
    ));
    assert!(!ran.exists(), "nothing ran before the approval");

    host.answer(ConnectionCommand::ApprovePlugin {
        fingerprint: request.fingerprint,
    })
    .expect("answer sent");
    wait_live(&host, |_| true);
    assert!(ran.exists(), "the approved plugin ran");
    host.shutdown().expect("host stops");
}
