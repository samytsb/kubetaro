//! The launch rule over real hosts, without any cluster: temp kubeconfigs, the
//! in-process fake cluster of `tests`, an exec plugin that leaves a marker file when it
//! runs, and a local TCP listener that must stay silent.
//!
//! - The no-context start reads the context list and nothing else: no plugin runs, no
//!   connection is made, no file is written, every command is refused.
//! - A pick starts exactly the host of a `--context` launch and connects the same way.
//! - The context opened is saved before the host's start returns, which ends the first
//!   launch: the next launch without the flag opens the kubeconfig's current-context
//!   at once; an open that cannot succeed (oidc) is never saved.
//! - "Last opened" is per context, even for two contexts on one cluster and user.
//! - "Open a kubeconfig file…" refuses a file that cannot serve, quietly, and adds a
//!   good one after the others: remembered in the preferences (read at each launch,
//!   never deciding which context opens), or for this run only without a writer.
//! - A remembered file with a problem never blocks a launch; "Forget" removes it and
//!   never touches the file on disk.

use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use kd_api::codes::param;
use kd_api::connection::ConnectionState;
use kd_api::protected::{ExecShellChoice, ProtectedAction};
use kd_api::view::TableId;
use kd_api::{Code, Command, Freshness, Generation, Kind, ObjectKey};
use kd_core::auth::{AuthOptions, MemoryApprovals, exec_approval};
use kd_core::kubeconfig::{Kubeconfig, KubeconfigSources};
use kd_core::live::ResolvedEnv;

use super::tests::{Fixture, STEP, dataset_pods, pods_cluster, start_live, wait_live};
use crate::cli::CliArgs;
use crate::environment::Env;
use crate::host::{HostError, HostPhase};
use crate::launch::{self, LaunchDecision, OpenReason, PickReason};
use crate::live::{
    AddedKubeconfig, AddedState, ContextList, Host, HostChoice, LiveConfig, NoContextHost,
    PluginEnv, read_contexts,
};
use crate::settings::{
    AppDirs, MAX_REMEMBERED_KUBECONFIGS, Preferences, PreferencesWriter, load_approvals,
    load_preferences, save_approvals, save_preferences,
};

/// The exec context of the witness kubeconfig, its `current-context`.
const EXEC_CONTEXT: &str = "prod-eu-west";

/// The token context of the witness kubeconfig.
const TOKEN_CONTEXT: &str = "kind-lab";

/// A temp folder with a kubeconfig whose servers are a local listener, and an exec
/// plugin that writes a marker file when it runs.
struct Witness {
    dir: tempfile::TempDir,
    listener: TcpListener,
}

impl Witness {
    fn new() -> Witness {
        let dir = tempfile::tempdir().expect("temp folder");
        let listener = TcpListener::bind("127.0.0.1:0").expect("a local listener");
        listener.set_nonblocking(true).expect("non-blocking");
        let port = listener.local_addr().expect("its address").port();
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&bin).expect("bin folder");
        let plugin = bin.join("kd-marker-plugin");
        let marker = dir.path().join("plugin-ran");
        let script = format!(
            "#!/bin/sh\n\
             : > '{}'\n\
             echo '{{\"apiVersion\":\"client.authentication.k8s.io/v1\",\"kind\":\"ExecCredential\",\"status\":{{\"token\":\"kd-witness-exec-token\"}}}}'\n",
            marker.display()
        );
        std::fs::write(&plugin, script).expect("plugin script");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&plugin, std::fs::Permissions::from_mode(0o755))
                .expect("plugin mode");
        }
        let kubeconfig = format!(
            "apiVersion: v1\n\
             kind: Config\n\
             current-context: {EXEC_CONTEXT}\n\
             clusters:\n\
             \x20 - name: witness\n\
             \x20   cluster:\n\
             \x20     server: https://127.0.0.1:{port}\n\
             contexts:\n\
             \x20 - name: {EXEC_CONTEXT}\n\
             \x20   context:\n\
             \x20     cluster: witness\n\
             \x20     user: plugin-user\n\
             \x20 - name: {TOKEN_CONTEXT}\n\
             \x20   context:\n\
             \x20     cluster: witness\n\
             \x20     user: token-user\n\
             users:\n\
             \x20 - name: plugin-user\n\
             \x20   user:\n\
             \x20     exec:\n\
             \x20       apiVersion: client.authentication.k8s.io/v1\n\
             \x20       command: kd-marker-plugin\n\
             \x20       interactiveMode: Never\n\
             \x20 - name: token-user\n\
             \x20   user:\n\
             \x20     token: kd-witness-static-token\n"
        );
        std::fs::write(dir.path().join("kubeconfig.yaml"), kubeconfig).expect("kubeconfig");
        let witness = Witness { dir, listener };
        witness.approve_plugin();
        witness
    }

    fn marker(&self) -> PathBuf {
        self.dir.path().join("plugin-ran")
    }

    /// The witness kubeconfig (the `--kubeconfig` of [`Witness::config`]).
    fn kubeconfig(&self) -> PathBuf {
        self.dir.path().join("kubeconfig.yaml")
    }

    /// The port of the listener (the server of the witness contexts).
    fn port(&self) -> u16 {
        self.listener.local_addr().expect("its address").port()
    }

    /// Writes `text` to `name` in the temp folder.
    fn file(&self, name: &str, text: &str) -> PathBuf {
        write(self.dir.path(), name, text.as_bytes())
    }

    /// The witness kubeconfig with `current-context: current` (none for `None`).
    fn kubeconfig_text_with_current(&self, current: Option<&str>) -> String {
        let text = std::fs::read_to_string(self.kubeconfig()).expect("the witness kubeconfig");
        let line = format!("current-context: {EXEC_CONTEXT}\n");
        match current {
            Some(current) => text.replace(&line, &format!("current-context: {current}\n")),
            None => text.replace(&line, ""),
        }
    }

    /// Records the approval of the exec plugin of `context` resolved from `sources`, as
    /// if an earlier session had approved it.
    fn approve(&self, sources: &KubeconfigSources, context: &str) {
        let config = self.config();
        let kubeconfig = Kubeconfig::load(sources).expect("kubeconfig");
        let spec = kubeconfig.resolve(Some(context)).expect("exec context");
        let mut options = AuthOptions::new(Arc::new(MemoryApprovals::default()));
        if let PluginEnv::Fixed(variables) = &config.env {
            options.env = ResolvedEnv::from_pairs(variables.clone());
        }
        let approval = exec_approval(&spec, &options)
            .expect("approval")
            .expect("an exec context");
        let file = config.dirs.approvals_file();
        let (mut approvals, _) = load_approvals(&file);
        approvals.insert(&approval.fingerprint.0);
        save_approvals(&file, &approvals).expect("approvals saved");
    }

    fn dirs(&self) -> AppDirs {
        let root = self.dir.path();
        AppDirs {
            config: root.join("config"),
            data: root.join("data"),
            cache: root.join("cache"),
            logs: root.join("logs"),
        }
    }

    /// The configuration `main` builds without `--context`, with the preferences.
    fn config(&self) -> LiveConfig {
        let bin = self.dir.path().join("bin").display().to_string();
        let mut config = LiveConfig::new(
            self.dirs(),
            PluginEnv::Fixed(vec![("PATH".to_string(), bin)]),
        );
        config.kubeconfig_flags = vec![self.dir.path().join("kubeconfig.yaml")];
        config.preferences = Some(PreferencesWriter::new(self.dirs().preferences_file()));
        config.tuning.streaming_lists = false;
        config.tuning.overview_probe_every = None;
        config
    }

    /// Records the approval of the exec plugin, as if an earlier session had approved
    /// it: a host on that context would run it at once.
    fn approve_plugin(&self) {
        let config = self.config();
        let sources = KubeconfigSources::resolve(&config.kubeconfig_flags, None, None, &[]);
        self.approve(&sources, EXEC_CONTEXT);
    }

    /// The connections the listener got since the last call.
    fn connections(&self) -> usize {
        let mut count = 0;
        loop {
            match self.listener.accept() {
                Ok(_) => count += 1,
                Err(error) if error.kind() == ErrorKind::WouldBlock => return count,
                Err(error) => panic!("listener: {error}"),
            }
        }
    }

    /// Every file and folder of the temp folder ([`tree`]).
    fn tree(&self) -> BTreeSet<(PathBuf, u64, Option<std::time::SystemTime>)> {
        tree(self.dir.path())
    }
}

/// Every file and folder under `root`, with its size and modification time.
fn tree(root: &Path) -> BTreeSet<(PathBuf, u64, Option<std::time::SystemTime>)> {
    let mut found = BTreeSet::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).expect("read folder").flatten() {
            let path = entry.path();
            let metadata = entry.metadata().ok();
            let modified = metadata
                .as_ref()
                .and_then(|metadata| metadata.modified().ok());
            if path.is_dir() {
                folders.push(path.clone());
                found.insert((path, 0, None));
            } else {
                let size = metadata.map_or(0, |metadata| metadata.len());
                found.insert((path, size, modified));
            }
        }
    }
    found
}

/// Waits until `condition` holds, at most [`STEP`].
fn eventually(mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + STEP;
    while Instant::now() < deadline {
        if condition() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    condition()
}

#[test]
fn the_witnesses_see_a_host_that_starts_on_the_current_context() {
    // The control of `a_start_with_no_context_runs_nothing_and_sends_nothing`: a live
    // host on the kubeconfig's current context runs the approved plugin at once, which
    // leaves the marker.
    let witness = Witness::new();
    let server = pods_cluster("dev", &[]);
    let host = start_live(witness.config(), &server);
    assert!(
        eventually(|| witness.marker().exists()),
        "the plugin did not run: {:?}",
        host.status().connection
    );
    host.shutdown().expect("host stops");
}

#[test]
fn after_the_first_launch_the_current_context_opens_at_once() {
    // Once a context was opened in the app, a plain launch opens the kubeconfig's
    // current context, as the app always did: its plugin runs at once.
    let witness = Witness::new();
    let mut config = witness.config();
    let writer = PreferencesWriter::new(config.dirs.preferences_file());
    if let Some(thread) = writer.set_last_context(TOKEN_CONTEXT) {
        thread.join().expect("written");
    }
    config.preferences = Some(writer);
    let (choice, decision) = launch::plan(config);
    assert_eq!(
        decision,
        LaunchDecision::Open {
            context: EXEC_CONTEXT.to_string(),
            reason: OpenReason::CurrentContext
        }
    );
    let HostChoice::Live(config) = choice else {
        panic!("{choice:?}");
    };
    assert_eq!(config.context.as_deref(), Some(EXEC_CONTEXT));
    let server = pods_cluster("dev", &[]);
    let host = start_live(*config, &server);
    assert!(
        eventually(|| witness.marker().exists()),
        "the plugin did not run: {:?}",
        host.status().connection
    );
    host.shutdown().expect("host stops");
}

/// The exec context of the kubeconfig the witness remembers as opened in the app (its
/// plugin approved, its file setting it as `current-context`).
const REMEMBERED_CONTEXT: &str = "prod-remembered";

#[test]
fn a_start_with_no_context_runs_nothing_and_sends_nothing() {
    let witness = Witness::new();
    // Files opened in the app in an earlier session: an exec context on the listener,
    // its plugin approved, which names itself as `current-context`; a file gone since;
    // a FIFO. The start reads them like the other kubeconfig files: local reads only.
    let remembered = witness.file(
        "remembered.yaml",
        &format!(
            "apiVersion: v1\n\
             kind: Config\n\
             current-context: {REMEMBERED_CONTEXT}\n\
             clusters:\n\
             \x20 - name: remembered\n\
             \x20   cluster:\n\
             \x20     server: https://127.0.0.1:{}\n\
             contexts:\n\
             \x20 - name: {REMEMBERED_CONTEXT}\n\
             \x20   context:\n\
             \x20     cluster: remembered\n\
             \x20     user: remembered-user\n\
             users:\n\
             \x20 - name: remembered-user\n\
             \x20   user:\n\
             \x20     exec:\n\
             \x20       apiVersion: client.authentication.k8s.io/v1\n\
             \x20       command: kd-marker-plugin\n\
             \x20       interactiveMode: Never\n",
            witness.port()
        ),
    );
    witness.approve(
        &KubeconfigSources {
            files: vec![witness.kubeconfig()],
            added: vec![remembered.clone()],
            ..KubeconfigSources::default()
        },
        REMEMBERED_CONTEXT,
    );
    let gone = witness.dir.path().join("gone.yaml");
    let mut remembered_files = vec![remembered.clone(), gone.clone()];
    #[cfg(unix)]
    let fifo = {
        let fifo = witness.dir.path().join("fifo.yaml");
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .expect("mkfifo runs");
        assert!(made.success());
        remembered_files.push(fifo.clone());
        fifo
    };
    save_preferences(
        &witness.dirs().preferences_file(),
        &Preferences {
            kubeconfig_files: remembered_files,
            ..Preferences::default()
        },
    )
    .expect("preferences");
    let before = witness.tree();
    let (choice, decision) = launch::plan(witness.config());
    assert_eq!(
        decision,
        LaunchDecision::Pick {
            reason: PickReason::FirstLaunch
        }
    );
    assert!(matches!(choice, HostChoice::NoContext(_)), "{choice:?}");
    // A blank `--context` is no flag: on a first launch, the same picker (never the
    // current-context).
    let blank = LiveConfig {
        context: Some(" \t".to_string()),
        ..witness.config()
    };
    let (blank_choice, blank_decision) = launch::plan(blank);
    assert_eq!(blank_decision, decision);
    let HostChoice::NoContext(blank_config) = blank_choice else {
        panic!("{blank_choice:?}");
    };
    assert_eq!(blank_config.context, None);
    let host = Host::start_with_waker(choice, || panic!("nothing wakes the UI"))
        .expect("no-context start");
    let Host::NoContext(idle) = &host else {
        panic!("{host:?}");
    };

    // The list of the kubeconfig: none open, the current context only marked (the
    // launch source's: a remembered file never gives it).
    let list = idle.context_list();
    assert_eq!(list.current.as_deref(), Some(EXEC_CONTEXT));
    assert_eq!(list.error, None);
    let mut states = vec![
        AddedKubeconfig {
            path: remembered.clone(),
            state: AddedState::Read {
                contexts: vec![REMEMBERED_CONTEXT.to_string()],
            },
        },
        AddedKubeconfig {
            path: gone.clone(),
            state: AddedState::Failed {
                code: Code::AuthKubeconfigNotFound,
                params: kd_api::Params::from([(
                    param::PATH.to_string(),
                    gone.display().to_string(),
                )]),
            },
        },
    ];
    #[cfg(unix)]
    states.push(AddedKubeconfig {
        path: fifo.clone(),
        state: AddedState::Failed {
            code: Code::AuthKubeconfigInvalid,
            params: kd_api::Params::from([(param::PATH.to_string(), fifo.display().to_string())]),
        },
    });
    assert_eq!(list.added, states);
    assert_eq!(list.files, [witness.kubeconfig(), remembered.clone()]);
    let rows: Vec<(&str, bool, bool, Env, bool, bool)> = host
        .contexts()
        .iter()
        .map(|entry| {
            (
                entry.name.as_str(),
                entry.current,
                entry.kubeconfig_current,
                entry.env,
                entry.env_guessed,
                entry.cached_at.is_some(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            (EXEC_CONTEXT, false, true, Env::Prod, true, false),
            (TOKEN_CONTEXT, false, false, Env::Local, true, false),
            (REMEMBERED_CONTEXT, false, false, Env::Prod, true, false),
        ]
    );

    // Nothing runs, nothing is sent, nothing is written.
    let generation = Generation::default();
    let filter = Command::SetFilter {
        table: TableId::Pods,
        text: "api".to_string(),
    };
    assert_eq!(host.send(generation, filter), Err(HostError::Stopped));
    // A host that is not live refuses the protected actions too: no reveal, no exec,
    // no confirmation reaches anything.
    let protected = [
        Command::RequestProtectedAction {
            action: ProtectedAction::RevealKey {
                secret: ObjectKey::namespaced(Kind::Secret, "payments", "db-credentials"),
                key: "password".to_string(),
            },
        },
        Command::RequestProtectedAction {
            action: ProtectedAction::Exec {
                pod: ObjectKey::namespaced(Kind::Pod, "payments", "api-0"),
                container: "app".to_string(),
                shell: ExecShellChoice::Settings,
                language: "en".to_string(),
            },
        },
        Command::ConfirmProtectedAction {
            request: 1,
            typed: EXEC_CONTEXT.to_string(),
        },
    ];
    for command in protected {
        assert_eq!(
            host.send(generation, command.clone()),
            Err(HostError::Stopped),
            "{command:?}"
        );
    }
    assert!(host.events().drain().is_empty());
    assert!(
        host.events()
            .recv_timeout(Duration::from_millis(300))
            .is_none()
    );
    let status = host.status();
    assert_eq!(status.phase, HostPhase::NoContext);
    assert_eq!(status.connection.state, ConnectionState::Offline);
    assert_eq!(status.connection.context, None);
    assert!(status.lists.is_empty() && status.objects.is_empty());
    assert_eq!(host.pods().load().row_count(), 0);
    assert!(host.kinds().load().kinds.is_empty());
    assert!(host.wait_for(Duration::ZERO, |status| status.phase
        == HostPhase::NoContext));
    assert!(!host.core_stopped());
    let report = host.diagnostic_report(&crate::ReportEnv::default());
    assert!(report.contains("live, no context"), "{report}");
    assert!(!report.contains(EXEC_CONTEXT), "{report}");
    // The files opened in the app never show in the report.
    assert!(!report.contains(REMEMBERED_CONTEXT), "{report}");
    assert!(!report.contains("remembered.yaml"), "{report}");
    assert!(!report.contains("gone.yaml"), "{report}");

    assert!(!witness.marker().exists(), "the plugin ran");
    assert_eq!(witness.connections(), 0, "a connection was made");
    assert_eq!(witness.tree(), before, "a file was written");
    host.shutdown().expect("nothing to stop");
    assert!(!witness.marker().exists());
    assert_eq!(witness.connections(), 0);
    assert_eq!(witness.tree(), before);
}

#[test]
fn a_pick_starts_and_connects_exactly_like_a_start_with_the_context_flag() {
    let fixture = Fixture::new();
    let mut base = fixture.config(None);
    base.tuning.overview_probe_every = None;
    let preferences = fixture.root().join("config").join("preferences.toml");
    base.preferences = Some(PreferencesWriter::new(preferences.clone()));

    // `--context token-context`.
    let flag = LiveConfig {
        context: Some("token-context".to_string()),
        ..base.clone()
    };
    let (flag_choice, decision) = launch::plan(flag);
    assert_eq!(
        decision,
        LaunchDecision::Open {
            context: "token-context".to_string(),
            reason: OpenReason::Flag
        }
    );
    // No flag and nothing opened before (first launch): the picker, then a pick of the
    // same context. (The kubeconfig's current context, `kind-s1`, is not opened yet.)
    let (idle_choice, decision) = launch::plan(base.clone());
    assert_eq!(
        decision,
        LaunchDecision::Pick {
            reason: PickReason::FirstLaunch
        }
    );
    let HostChoice::NoContext(idle_config) = idle_choice else {
        panic!("{idle_choice:?}");
    };
    let idle = NoContextHost::start(*idle_config);
    assert!(idle.contexts().iter().all(|entry| !entry.current));
    let picked = launch::pick(idle.config(), "token-context");
    let (HostChoice::Live(flag_config), HostChoice::Live(picked_config)) = (flag_choice, picked)
    else {
        panic!("two live hosts");
    };
    // The same configuration, field by field.
    assert_eq!(format!("{flag_config:?}"), format!("{picked_config:?}"));
    assert_eq!(flag_config.context, picked_config.context);
    assert_eq!(flag_config.kubeconfig_flags, picked_config.kubeconfig_flags);
    assert_eq!(
        flag_config.added_kubeconfigs,
        picked_config.added_kubeconfigs
    );
    assert_eq!(flag_config.env, picked_config.env);
    assert_eq!(flag_config.dirs, picked_config.dirs);
    assert_eq!(flag_config.settings, picked_config.settings);
    assert_eq!(flag_config.tuning, picked_config.tuning);
    assert_eq!(flag_config.home, picked_config.home);
    assert_eq!(flag_config.kubeconfig_env, picked_config.kubeconfig_env);

    // Both connect, and send the same requests.
    let session = |config: LiveConfig| {
        let server = pods_cluster("dev", &dataset_pods(2));
        let host = start_live(config, &server);
        // Saved before the start returned: the first launch is over (the next plain
        // launch opens the current-context).
        assert_eq!(
            load_preferences(&preferences).last_context.as_deref(),
            Some("token-context")
        );
        // Everything this cluster serves was asked: identity, version, both
        // discoveries, the Pods and the Events.
        wait_live(&host, |status| {
            status.object_count(Kind::Pod) == 2
                && status.freshness(Kind::Event, None) == Some(&Freshness::Live)
                && status.connection.identity.is_confirmed()
                && status.connection.server_version.is_some()
                && status.connection.eso_api.is_some()
        });
        assert!(eventually(|| host.kinds().load().discovered_at.is_some()));
        assert_eq!(
            host.status().connection.context.as_deref(),
            Some("token-context")
        );
        let current: Vec<String> = host
            .contexts()
            .iter()
            .filter(|entry| entry.current)
            .map(|entry| entry.name.clone())
            .collect();
        assert_eq!(current, ["token-context"]);
        host.shutdown().expect("host stops");
        let requests: BTreeSet<(String, String)> = server
            .requests()
            .iter()
            .map(|request| (request.method.to_string(), request.path.clone()))
            .collect();
        assert!(server.unmatched().is_empty(), "{:?}", server.unmatched());
        requests
    };
    let picked_requests = session(*picked_config);
    // The launch with the flag, as a new process: no last context saved yet.
    std::fs::remove_file(&preferences).expect("forget the last context");
    let flag_config = LiveConfig {
        preferences: Some(PreferencesWriter::new(preferences.clone())),
        ..*flag_config
    };
    let flag_requests = session(flag_config);
    assert!(!picked_requests.is_empty());
    assert_eq!(picked_requests, flag_requests);

    // Before a pick, the list shows when the context was last opened, read from the
    // cache folder without opening or writing anything.
    let before = tree(fixture.root());
    let idle = NoContextHost::start(base.clone());
    let opened = idle
        .contexts()
        .iter()
        .find(|entry| entry.name == "token-context")
        .expect("listed");
    assert!(opened.cached_at.is_some() && !opened.current, "{opened:?}");
    let never: Vec<&str> = idle
        .contexts()
        .iter()
        .filter(|entry| entry.cached_at.is_none())
        .map(|entry| entry.name.as_str())
        .collect();
    assert!(never.contains(&"kind-s1"), "{never:?}");
    drop(idle);
    assert_eq!(tree(fixture.root()), before);

    // The next start without the flag (a new launch): the first launch is over, so
    // the kubeconfig's current context opens, as the app always did; the context
    // opened before is listed as such.
    let relaunched = LiveConfig {
        preferences: Some(PreferencesWriter::new(preferences.clone())),
        ..base.clone()
    };
    let (choice, decision) = launch::plan(relaunched);
    assert_eq!(
        decision,
        LaunchDecision::Open {
            context: "kind-s1".to_string(),
            reason: OpenReason::CurrentContext
        }
    );
    let HostChoice::Live(config) = choice else {
        panic!("{choice:?}");
    };
    assert_eq!(config.context.as_deref(), Some("kind-s1"));
    let list = read_contexts(&config);
    let current: Vec<&str> = list
        .contexts
        .iter()
        .filter(|entry| entry.current)
        .map(|entry| entry.name.as_str())
        .collect();
    assert_eq!(current, ["kind-s1"]);
    let opened = list
        .contexts
        .iter()
        .find(|entry| entry.name == "token-context")
        .expect("listed");
    assert!(!opened.current && opened.cached_at.is_some(), "{opened:?}");
    // The relaunch also repeats the context shown as `--context`.
    let args = CliArgs {
        context: Some("token-context".to_string()),
        ..CliArgs::default()
    }
    .relaunch_args(crate::clock::system_now());
    assert!(
        args.iter().any(|arg| arg == "--context=token-context"),
        "{args:?}"
    );
}

#[test]
fn environments_come_from_the_overrides_then_the_guess() {
    let fixture = Fixture::new();
    let mut config = fixture.config(None);
    let writer = PreferencesWriter::new(fixture.root().join("config").join("preferences.toml"));
    config.preferences = Some(writer.clone());
    let env_of = |config: &LiveConfig, name: &str| {
        read_contexts(config)
            .contexts
            .iter()
            .find(|entry| entry.name == name)
            .map(|entry| (entry.env, entry.env_guessed))
    };
    let arn = "arn:aws:eks:eu-west-1:123456789012:cluster/payments";
    assert_eq!(env_of(&config, "kind-s1"), Some((Env::Local, true)));
    assert_eq!(env_of(&config, arn), Some((Env::Unknown, true)));
    if let Some(thread) = writer.set_environment(arn, Some(Env::Prod)) {
        thread.join().expect("written");
    }
    if let Some(thread) = writer.set_environment("kind-s1", Some(Env::Unknown)) {
        thread.join().expect("written");
    }
    assert_eq!(env_of(&config, arn), Some((Env::Prod, false)));
    assert_eq!(env_of(&config, "kind-s1"), Some((Env::Unknown, false)));
    if let Some(thread) = writer.set_environment(arn, None) {
        thread.join().expect("written");
    }
    assert_eq!(env_of(&config, arn), Some((Env::Unknown, true)));
    // Without preferences: the guess.
    config.preferences = None;
    assert_eq!(env_of(&config, "kind-s1"), Some((Env::Local, true)));
}

/// Writes `text` to `name` in `dir`.
fn write(dir: &Path, name: &str, text: &[u8]) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, text).expect("write");
    path
}

#[test]
fn a_kubeconfig_file_is_added_for_this_run_or_refused_quietly() {
    let fixture = Fixture::new();
    let mut config = fixture.config(None);
    let before = read_contexts(&config);
    let dir = fixture.root();
    let refused = |config: &mut LiveConfig, path: &Path| {
        let (code, params) = config.add_kubeconfig_file(path).expect_err("refused");
        assert_eq!(
            params.get(param::PATH).map(String::as_str),
            Some(path.display().to_string().as_str()),
            "{params:?}"
        );
        // Never the text of the file.
        assert!(
            params.values().all(|value| !value.contains("kd-witness")),
            "{params:?}"
        );
        code
    };

    let missing = dir.join("missing.yaml");
    assert_eq!(refused(&mut config, &missing), Code::AuthKubeconfigNotFound);
    let not_yaml = write(dir, "not-yaml.yaml", b"kd-witness-text: [unclosed\n  - {");
    assert_eq!(refused(&mut config, &not_yaml), Code::AuthKubeconfigInvalid);
    let not_kubeconfig = write(dir, "list.yaml", b"- kd-witness-item\n- another\n");
    assert_eq!(
        refused(&mut config, &not_kubeconfig),
        Code::AuthKubeconfigInvalid
    );
    let mut big = b"# kd-witness-big\n".to_vec();
    big.resize(16 * 1024 * 1024 + 1, b'#');
    let too_big = write(dir, "big.yaml", &big);
    assert_eq!(refused(&mut config, &too_big), Code::AuthKubeconfigInvalid);
    let empty = write(dir, "empty.yaml", b"");
    assert_eq!(refused(&mut config, &empty), Code::AuthKubeconfigNoContexts);
    let no_context = write(
        dir,
        "clusters-only.yaml",
        b"apiVersion: v1\nkind: Config\nclusters:\n  - name: kd-witness\n    cluster:\n      server: https://k8s.test:6443\n",
    );
    assert_eq!(
        refused(&mut config, &no_context),
        Code::AuthKubeconfigNoContexts
    );
    // Only names the list has already (the first file of a name wins): it would add
    // no row, so it is refused rather than counted as one more file.
    let shadowed = write(
        dir,
        "admin.conf",
        b"apiVersion: v1\nkind: Config\nclusters:\n  - name: kubernetes\n    cluster:\n      server: https://10.9.9.9:6443\ncontexts:\n  - name: token-context\n    context:\n      cluster: kubernetes\n      user: admin\nusers:\n  - name: admin\n    user:\n      token: kd-witness-admin-token\n",
    );
    assert_eq!(
        refused(&mut config, &shadowed),
        Code::AuthKubeconfigNoNewContexts
    );
    // A FIFO (or a CA file that is one) is never opened: refused at once, the window
    // never waits for a writer that does not come.
    #[cfg(unix)]
    {
        // With an installation key, the list resolves every context for its "last
        // opened", which reads the CA files.
        kd_core::identity::InstallKey::load_or_create(&config.dirs.install_key_file())
            .expect("an installation key");
        let fifo = dir.join("fifo-config");
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .expect("mkfifo runs");
        assert!(made.success());
        let (done, wait) = std::sync::mpsc::channel();
        let mut probe = config.clone();
        let path = fifo.clone();
        std::thread::spawn(move || {
            let _ = done.send(probe.add_kubeconfig_file(&path).map_err(|(code, _)| code));
        });
        let added = wait
            .recv_timeout(Duration::from_secs(5))
            .expect("the FIFO is refused without waiting");
        assert_eq!(added, Err(Code::AuthKubeconfigInvalid));
        let with_fifo_ca = write(
            dir,
            "fifo-ca.yaml",
            format!(
                "apiVersion: v1\nkind: Config\nclusters:\n  - name: c\n    cluster:\n      server: https://fifo.k8s.test:6443\n      certificate-authority: {}\ncontexts:\n  - name: fifo-ca\n    context:\n      cluster: c\n      user: u\nusers:\n  - name: u\n    user:\n      token: t\n",
                fifo.display()
            )
            .as_bytes(),
        );
        let (done, wait) = std::sync::mpsc::channel();
        let mut probe = config.clone();
        std::thread::spawn(move || {
            let added = probe
                .add_kubeconfig_file(&with_fifo_ca)
                .map(|list| list.contexts.iter().any(|entry| entry.name == "fifo-ca"));
            let _ = done.send(added.map_err(|(code, _)| code));
        });
        let added = wait
            .recv_timeout(Duration::from_secs(5))
            .expect("a CA FIFO is never read");
        assert_eq!(added, Ok(true));
        // A device is never opened either, as the file (refused) or as its CA file (the
        // context is listed): one that blocks (`/dev/ptmx`, `/dev/tty`) or never ends
        // (`/dev/zero`).
        for device in ["/dev/ptmx", "/dev/tty", "/dev/zero"] {
            let device = Path::new(device);
            if !device.exists() {
                continue;
            }
            let (done, wait) = std::sync::mpsc::channel();
            let mut probe = config.clone();
            let path = device.to_path_buf();
            std::thread::spawn(move || {
                let _ = done.send(probe.add_kubeconfig_file(&path).map_err(|(code, _)| code));
            });
            let added = wait
                .recv_timeout(Duration::from_secs(5))
                .unwrap_or_else(|_| panic!("{} is refused without waiting", device.display()));
            assert_eq!(
                added,
                Err(Code::AuthKubeconfigInvalid),
                "{}",
                device.display()
            );
            let with_device_ca = write(
                dir,
                "device-ca.yaml",
                format!(
                    "apiVersion: v1\nkind: Config\nclusters:\n  - name: c\n    cluster:\n      server: https://device.k8s.test:6443\n      certificate-authority: {}\ncontexts:\n  - name: device-ca\n    context:\n      cluster: c\n      user: u\nusers:\n  - name: u\n    user:\n      token: t\n",
                    device.display()
                )
                .as_bytes(),
            );
            let (done, wait) = std::sync::mpsc::channel();
            let mut probe = config.clone();
            std::thread::spawn(move || {
                let added = probe
                    .add_kubeconfig_file(&with_device_ca)
                    .map(|list| list.contexts.iter().any(|entry| entry.name == "device-ca"));
                let _ = done.send(added.map_err(|(code, _)| code));
            });
            let added = wait
                .recv_timeout(Duration::from_secs(5))
                .unwrap_or_else(|_| panic!("a CA {} is never read", device.display()));
            assert_eq!(added, Ok(true), "{}", device.display());
        }
    }
    // Nothing changed.
    assert!(config.added_kubeconfigs.is_empty());
    assert_eq!(read_contexts(&config), before);

    // A good file: after the others; a name defined twice keeps the first file's.
    let extra = write(
        dir,
        "extra.yaml",
        b"apiVersion: v1\nkind: Config\nclusters:\n  - name: extra\n    cluster:\n      server: https://extra.k8s.test:6443\ncontexts:\n  - name: extra-dev\n    context:\n      cluster: extra\n      user: extra-user\n  - name: kind-s1\n    context:\n      cluster: extra\n      user: extra-user\nusers:\n  - name: extra-user\n    user:\n      token: kd-witness-extra-token\n",
    );
    let list = config.add_kubeconfig_file(&extra).expect("added");
    assert_eq!(list.error, None);
    assert_eq!(list.files.len(), before.files.len() + 1);
    assert_eq!(list.files.first(), before.files.first());
    assert_eq!(list.files.last(), Some(&extra));
    assert_eq!(list.current, before.current);
    let names: Vec<&str> = list
        .contexts
        .iter()
        .map(|entry| entry.name.as_str())
        .collect();
    let before_names: Vec<&str> = before
        .contexts
        .iter()
        .map(|entry| entry.name.as_str())
        .collect();
    assert_eq!(names[..before_names.len()], before_names[..]);
    assert_eq!(names.last(), Some(&"extra-dev"));
    let entry = |list: &crate::live::ContextList, name: &str| {
        list.contexts
            .iter()
            .find(|entry| entry.name == name)
            .cloned()
            .expect("listed")
    };
    assert_eq!(entry(&list, "kind-s1").server, "k8s.test:6443");
    assert_eq!(entry(&list, "extra-dev").server, "extra.k8s.test:6443");
    assert_eq!(entry(&list, "extra-dev").env, Env::Dev);
    // Not added twice; the next host reads it too (its exec plugins get it in
    // `KUBECONFIG`).
    assert_eq!(config.add_kubeconfig_file(&extra), Ok(list.clone()));
    assert_eq!(config.added_kubeconfigs, std::slice::from_ref(&extra));
    let picked = launch::pick(&config, "extra-dev");
    let HostChoice::Live(picked) = picked else {
        panic!("{picked:?}");
    };
    let target = super::setup::resolve(
        &super::setup::load(&picked).expect("loads"),
        picked.context.as_deref(),
        None,
    )
    .expect("the added context resolves");
    assert_eq!(target.name, "extra-dev");
    assert_eq!(target.kubeconfig_files.last(), Some(&extra));
    // A file that disappears later is skipped, like a `KUBECONFIG` entry: the list is
    // the one before, and the file is listed with its problem.
    std::fs::remove_file(&extra).expect("remove");
    let after = read_contexts(&config);
    assert_eq!(
        after.added,
        [crate::live::AddedKubeconfig {
            path: extra.clone(),
            state: crate::live::AddedState::Failed {
                code: Code::AuthKubeconfigNotFound,
                params: kd_api::Params::from([(
                    param::PATH.to_string(),
                    extra.display().to_string()
                )]),
            },
        }]
    );
    assert_eq!(
        crate::live::ContextList {
            added: Vec::new(),
            ..after
        },
        before
    );
}

/// A `--context` on a context whose auth the app does not support fails and is never
/// recorded as the context opened last: alone, it does not end the first launch.
#[test]
fn an_unsupported_context_never_becomes_the_last_one() {
    let fixture = Fixture::new();
    let preferences = fixture.root().join("config").join("preferences.toml");
    let writer = PreferencesWriter::new(preferences.clone());
    if let Some(thread) = writer.set_last_context("token-context") {
        thread.join().expect("written");
    }
    let mut config = fixture.config(Some("legacy-oidc"));
    config.tuning.overview_probe_every = None;
    config.preferences = Some(writer);
    let server = pods_cluster("dev", &dataset_pods(1));
    let host = start_live(config, &server);
    let failed = host.wait_for(Duration::from_secs(5), |status| {
        matches!(status.connection.state, ConnectionState::Failed { .. })
    });
    assert!(failed, "{:?}", host.status().connection.state);
    host.shutdown().expect("host stops");
    assert_eq!(
        load_preferences(&preferences).last_context.as_deref(),
        Some("token-context")
    );
    // A context was opened before: the next plain launch opens the current-context.
    let mut next = fixture.config(None);
    next.preferences = Some(PreferencesWriter::new(preferences.clone()));
    let (_, decision) = launch::plan(next);
    assert_eq!(
        decision,
        LaunchDecision::Open {
            context: "kind-s1".to_string(),
            reason: OpenReason::CurrentContext
        }
    );

    // Only the oidc context was ever tried: still the first launch, the picker.
    std::fs::remove_file(&preferences).expect("forget the last context");
    let mut config = fixture.config(Some("legacy-oidc"));
    config.tuning.overview_probe_every = None;
    config.preferences = Some(PreferencesWriter::new(preferences.clone()));
    let server = pods_cluster("dev", &dataset_pods(1));
    let host = start_live(config, &server);
    let failed = host.wait_for(Duration::from_secs(5), |status| {
        matches!(status.connection.state, ConnectionState::Failed { .. })
    });
    assert!(failed, "{:?}", host.status().connection.state);
    host.shutdown().expect("host stops");
    assert_eq!(load_preferences(&preferences).last_context, None);
    let mut next = fixture.config(None);
    next.preferences = Some(PreferencesWriter::new(preferences));
    let (_, decision) = launch::plan(next);
    assert_eq!(
        decision,
        LaunchDecision::Pick {
            reason: PickReason::FirstLaunch
        }
    );
}

/// The launch rule reads its inputs from the files: the preferences (a first launch
/// until they hold a context name in `last_context`) and the kubeconfig (its
/// `current-context` opens only when listed whole, with its cluster and user entries,
/// and supported). Every other case gives the picker on the no-context host, and
/// nothing connects.
#[test]
fn the_launch_rule_reads_the_preferences_and_the_kubeconfig() {
    let witness = Witness::new();
    let preferences = witness.dirs().preferences_file();
    let plan = |config: LiveConfig| {
        let (choice, decision) = launch::plan(config);
        match (&decision, &choice) {
            (LaunchDecision::Open { context, .. }, HostChoice::Live(config)) => {
                assert_eq!(config.context.as_deref(), Some(context.as_str()));
            }
            (LaunchDecision::Pick { .. }, HostChoice::NoContext(config)) => {
                assert_eq!(config.context, None);
            }
            _ => panic!("{decision:?} with {choice:?}"),
        }
        decision
    };
    let pick = |reason| LaunchDecision::Pick { reason };
    let current = |context: &str| LaunchDecision::Open {
        context: context.to_string(),
        reason: OpenReason::CurrentContext,
    };

    // No preferences at all (no file path): a first launch.
    let config = LiveConfig {
        preferences: None,
        ..witness.config()
    };
    assert_eq!(plan(config), pick(PickReason::FirstLaunch));
    // A preferences file without a context name: a first launch.
    std::fs::create_dir_all(&witness.dirs().config).expect("config folder");
    for text in [
        "language = \"de\"\n",
        "last_context = \"  \"\n",
        "last_context = \"\"\n",
        "language = \"fr\"\nlast_context = 3\n",
    ] {
        std::fs::write(&preferences, text).expect("preferences");
        assert_eq!(
            plan(witness.config()),
            pick(PickReason::FirstLaunch),
            "{text}"
        );
    }
    // A context was opened before: the current-context of the witness.
    std::fs::write(
        &preferences,
        format!("last_context = \"{TOKEN_CONTEXT}\"\n"),
    )
    .expect("preferences");
    assert_eq!(plan(witness.config()), current(EXEC_CONTEXT));

    // Other kubeconfigs, after the first launch: `x` names CLUSTER and USER.
    let template = "apiVersion: v1
kind: Config
CURRENT
clusters:
  - name: here
    cluster:
      server: https://127.0.0.1:PORT
contexts:
  - name: x
    context:
      cluster: CLUSTER
      user: USER
  - name: legacy
    context:
      cluster: here
      user: oidc-user
users:
  - name: token-user
    user:
      token: kd-witness-token
  - name: oidc-user
    user:
      auth-provider:
        name: oidc
";
    let port = witness
        .listener
        .local_addr()
        .expect("its address")
        .port()
        .to_string();
    let shapes = [
        ("current-context: x", "here", "token-user", current("x")),
        // Listed without its cluster entry: not in the kubeconfig for kd-core
        // (`auth.context_not_found`), the picker.
        (
            "current-context: x",
            "nowhere",
            "token-user",
            pick(PickReason::CurrentGone),
        ),
        // Without its user entry: its auth is unknown.
        (
            "current-context: x",
            "here",
            "nobody",
            pick(PickReason::CurrentUnsupported),
        ),
        (
            "current-context: legacy",
            "here",
            "token-user",
            pick(PickReason::CurrentUnsupported),
        ),
        (
            "current-context: gone",
            "here",
            "token-user",
            pick(PickReason::CurrentGone),
        ),
        ("", "here", "token-user", pick(PickReason::NoCurrentContext)),
        (
            "current-context: \" \"",
            "here",
            "token-user",
            pick(PickReason::NoCurrentContext),
        ),
    ];
    let file = witness.dir.path().join("shape.yaml");
    for (current_line, cluster, user, expected) in shapes {
        let text = template
            .replace("CURRENT", current_line)
            .replace("PORT", &port)
            .replace("CLUSTER", cluster)
            .replace("USER", user);
        std::fs::write(&file, &text).expect("kubeconfig");
        let config = LiveConfig {
            kubeconfig_flags: vec![file.clone()],
            ..witness.config()
        };
        assert_eq!(read_contexts(&config).error, None, "{text}");
        assert_eq!(plan(config), expected, "{text}");
    }
    // A `--kubeconfig` that is missing or is not a kubeconfig: the picker, with the
    // reason in the list.
    let not_yaml = write(
        witness.dir.path(),
        "not-yaml.yaml",
        b"kd-witness: [unclosed",
    );
    for (path, code) in [
        (
            witness.dir.path().join("missing.yaml"),
            Code::AuthKubeconfigNotFound,
        ),
        (not_yaml, Code::AuthKubeconfigInvalid),
    ] {
        let config = LiveConfig {
            kubeconfig_flags: vec![path],
            ..witness.config()
        };
        assert_eq!(
            read_contexts(&config).error.map(|(code, _)| code),
            Some(code)
        );
        assert_eq!(plan(config), pick(PickReason::NoCurrentContext));
    }

    assert!(!witness.marker().exists(), "the plugin ran");
    assert_eq!(witness.connections(), 0, "a connection was made");
}

/// "Last opened" is the time of each context's own last session: `token-context` and
/// the EKS ARN share their cluster and user (one cache partition), yet opening one
/// never dates the other.
#[test]
fn last_opened_is_per_context_even_on_one_partition() {
    let fixture = Fixture::new();
    let arn = "arn:aws:eks:eu-west-1:123456789012:cluster/payments";
    let session = |context: &str| {
        let mut config = fixture.config(Some(context));
        config.tuning.overview_probe_every = None;
        let server = pods_cluster("dev", &dataset_pods(2));
        let host = start_live(config, &server);
        wait_live(&host, |status| status.object_count(Kind::Pod) == 2);
        host.shutdown().expect("host stops");
        // Distinct times, whatever the clock resolution of the file system.
        std::thread::sleep(Duration::from_millis(50));
    };
    let opened = |name: &str| {
        read_contexts(&fixture.config(None))
            .contexts
            .iter()
            .find(|entry| entry.name == name)
            .and_then(|entry| entry.cached_at)
    };
    session("token-context");
    session(arn);
    let arn_opened = opened(arn).expect("the ARN context has a cache");
    let first = opened("token-context").expect("token-context has a cache");
    assert!(first < arn_opened, "{first} < {arn_opened}");
    session("token-context");
    let again = opened("token-context").expect("token-context has a cache");
    assert!(again > arn_opened, "{again} > {arn_opened}");
    assert_eq!(
        opened(arn),
        Some(arn_opened),
        "the ARN context keeps its own time"
    );
}

// ------------------------------------------------------------ files opened in the app

/// A kubeconfig as "Open a kubeconfig file…" picks one: `contexts` on its own cluster
/// `cluster` (server `server`) and a static token user `user-<cluster>`; `current` as
/// its `current-context`.
fn opened(current: Option<&str>, cluster: &str, server: &str, contexts: &[&str]) -> String {
    let mut text = String::from("apiVersion: v1\nkind: Config\n");
    if let Some(current) = current {
        text.push_str(&format!("current-context: {current}\n"));
    }
    text.push_str(&format!(
        "clusters:\n  - name: {cluster}\n    cluster:\n      server: {server}\nusers:\n  - name: user-{cluster}\n    user:\n      token: kd-witness-opened-token\ncontexts:\n"
    ));
    for context in contexts {
        text.push_str(&format!(
            "  - name: {context}\n    context:\n      cluster: {cluster}\n      user: user-{cluster}\n"
        ));
    }
    text
}

/// The context names of `list`, in order.
fn names_of(list: &ContextList) -> Vec<&str> {
    list.contexts
        .iter()
        .map(|entry| entry.name.as_str())
        .collect()
}

/// The bytes and the modification time of `path` (to show that nothing wrote it).
fn stamp(path: &Path) -> (Vec<u8>, Option<std::time::SystemTime>) {
    (
        std::fs::read(path).expect("read"),
        std::fs::metadata(path)
            .and_then(|metadata| metadata.modified())
            .ok(),
    )
}

/// The state of a file read that adds `contexts`.
fn read_state(path: &Path, contexts: &[&str]) -> AddedKubeconfig {
    AddedKubeconfig {
        path: path.to_path_buf(),
        state: AddedState::Read {
            contexts: contexts.iter().map(|name| name.to_string()).collect(),
        },
    }
}

/// With a preferences writer, a file opened in the app is in `preferences.toml` when
/// "Open a kubeconfig file…" returns, and the next launch (a new writer, the launch
/// rule, the no-context start on the same folder) lists it with its contexts. Without a
/// writer it holds for the run only, and the file is not written.
#[test]
fn an_opened_file_is_remembered_and_listed_at_the_next_launch() {
    let witness = Witness::new();
    let preferences = witness.dirs().preferences_file();
    let lab = witness.file(
        "lab.yaml",
        &opened(
            None,
            "extra",
            "https://extra.k8s.test:6443",
            &["kind-extra"],
        ),
    );
    let mut config = witness.config();
    let list = config.add_kubeconfig_file(&lab).expect("accepted");
    // Written before the list shows it.
    let saved = load_preferences(&preferences);
    assert_eq!(saved.kubeconfig_files, std::slice::from_ref(&lab));
    // Remembering a file never ends the first launch.
    assert_eq!(saved.last_context, None);
    assert!(config.added_kubeconfigs.is_empty());
    assert_eq!(config.added_kubeconfig_files(), std::slice::from_ref(&lab));
    assert_eq!(names_of(&list), [EXEC_CONTEXT, TOKEN_CONTEXT, "kind-extra"]);
    assert_eq!(list.added, [read_state(&lab, &["kind-extra"])]);
    assert_eq!(list.files, [witness.kubeconfig(), lab.clone()]);

    // The next launch, as a new process: a new writer reads the file.
    let (choice, decision) = launch::plan(witness.config());
    assert_eq!(
        decision,
        LaunchDecision::Pick {
            reason: PickReason::FirstLaunch
        }
    );
    let HostChoice::NoContext(next) = choice else {
        panic!("{choice:?}");
    };
    let idle = NoContextHost::start(*next);
    assert_eq!(
        names_of(idle.context_list()),
        [EXEC_CONTEXT, TOKEN_CONTEXT, "kind-extra"]
    );
    assert_eq!(idle.context_list().added, list.added);
    assert_eq!(idle.context_list().files, list.files);

    // Without a writer: for this run only; the preferences file is not written.
    let before = stamp(&preferences);
    let other = witness.file(
        "other.yaml",
        &opened(
            None,
            "other",
            "https://other.k8s.test:6443",
            &["kind-other"],
        ),
    );
    let mut alone = LiveConfig {
        preferences: None,
        ..witness.config()
    };
    let list = alone.add_kubeconfig_file(&other).expect("accepted");
    assert_eq!(alone.added_kubeconfigs, std::slice::from_ref(&other));
    assert_eq!(list.added, [read_state(&other, &["kind-other"])]);
    assert_eq!(stamp(&preferences), before);
    assert_eq!(
        load_preferences(&preferences).kubeconfig_files,
        std::slice::from_ref(&lab)
    );
    assert!(!witness.marker().exists(), "the plugin ran");
    assert_eq!(witness.connections(), 0, "a connection was made");
}

/// A refused file writes nothing (the preferences bytes and time unchanged): missing,
/// not YAML, a FIFO, a folder, no context, no new context, a launch source picked again,
/// and one more than the cap (the remembered files and those of this run together),
/// which is accepted once a file is forgotten.
#[test]
fn a_refused_file_writes_nothing_and_the_cap_holds() {
    let witness = Witness::new();
    let preferences = witness.dirs().preferences_file();
    let server = "https://cap.k8s.test:6443";
    let mut config = witness.config();
    let first = witness.file(
        "first.yaml",
        &opened(None, "c-first", server, &["ctx-first"]),
    );
    config.add_kubeconfig_file(&first).expect("accepted");
    let before = stamp(&preferences);
    let refused = |config: &mut LiveConfig, path: &Path| {
        let (code, params) = config.add_kubeconfig_file(path).expect_err("refused");
        assert_eq!(
            params.get(param::PATH).map(String::as_str),
            Some(path.display().to_string().as_str()),
            "{params:?}"
        );
        assert!(
            params.values().all(|value| !value.contains("kd-witness")),
            "{params:?}"
        );
        code
    };
    let dir = witness.dir.path();
    assert_eq!(
        refused(&mut config, &dir.join("missing.yaml")),
        Code::AuthKubeconfigNotFound
    );
    let not_yaml = witness.file("not-yaml.yaml", "kd-witness: [unclosed\n  - {");
    assert_eq!(refused(&mut config, &not_yaml), Code::AuthKubeconfigInvalid);
    let folder = dir.join("folder");
    std::fs::create_dir_all(&folder).expect("a folder");
    witness.file(
        "folder/inside.yaml",
        &opened(None, "c-in", server, &["ctx-inside"]),
    );
    assert_eq!(refused(&mut config, &folder), Code::AuthKubeconfigInvalid);
    let clusters_only = witness.file(
        "clusters-only.yaml",
        "apiVersion: v1\nkind: Config\nclusters:\n  - name: c\n    cluster:\n      server: https://k8s.test:6443\n",
    );
    assert_eq!(
        refused(&mut config, &clusters_only),
        Code::AuthKubeconfigNoContexts
    );
    let shadowed = witness.file(
        "shadowed.yaml",
        &opened(None, "c-shadow", server, &[TOKEN_CONTEXT, EXEC_CONTEXT]),
    );
    assert_eq!(
        refused(&mut config, &shadowed),
        Code::AuthKubeconfigNoNewContexts
    );
    // The `--kubeconfig` file picked again: it is read already, as a launch source.
    assert_eq!(
        refused(&mut config, &witness.kubeconfig()),
        Code::AuthKubeconfigNoNewContexts
    );
    #[cfg(unix)]
    {
        let fifo = dir.join("fifo.yaml");
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .expect("mkfifo runs");
        assert!(made.success());
        let (done, wait) = std::sync::mpsc::channel();
        let mut probe = config.clone();
        let path = fifo.clone();
        std::thread::spawn(move || {
            let _ = done.send(probe.add_kubeconfig_file(&path).map_err(|(code, _)| code));
        });
        let added = wait
            .recv_timeout(Duration::from_secs(5))
            .expect("the FIFO is refused without waiting");
        assert_eq!(added.err(), Some(Code::AuthKubeconfigInvalid));
    }
    assert_eq!(
        stamp(&preferences),
        before,
        "a refusal wrote the preferences"
    );
    assert_eq!(
        config.added_kubeconfig_files(),
        std::slice::from_ref(&first)
    );

    // The cap: the remembered files and the files of this run together.
    let run_only = witness.file(
        "run-only.yaml",
        &opened(None, "c-run", server, &["ctx-run"]),
    );
    config.added_kubeconfigs.push(run_only.clone());
    for index in 2..MAX_REMEMBERED_KUBECONFIGS {
        let file = witness.file(
            &format!("cap-{index}.yaml"),
            &opened(
                None,
                &format!("c-{index}"),
                server,
                &[&format!("ctx-{index}")],
            ),
        );
        config.add_kubeconfig_file(&file).expect("under the cap");
    }
    assert_eq!(
        config.added_kubeconfig_files().len(),
        MAX_REMEMBERED_KUBECONFIGS
    );
    assert_eq!(
        load_preferences(&preferences).kubeconfig_files.len(),
        MAX_REMEMBERED_KUBECONFIGS - 1
    );
    let before = stamp(&preferences);
    let one_more = witness.file(
        "one-more.yaml",
        &opened(None, "c-more", server, &["ctx-more"]),
    );
    assert_eq!(
        refused(&mut config, &one_more),
        Code::AuthKubeconfigTooManyFiles
    );
    assert_eq!(stamp(&preferences), before, "the cap wrote the preferences");
    // A file already opened is still read again, under the cap.
    assert!(config.add_kubeconfig_file(&first).is_ok());
    // One forgotten (here the file of this run): the next one is accepted.
    let list = config.forget_kubeconfig_file(&run_only);
    assert!(!names_of(&list).contains(&"ctx-run"));
    let list = config
        .add_kubeconfig_file(&one_more)
        .expect("accepted after a forget");
    assert!(names_of(&list).contains(&"ctx-more"));
    let saved = load_preferences(&preferences).kubeconfig_files;
    assert_eq!(saved.len(), MAX_REMEMBERED_KUBECONFIGS);
    assert_eq!(saved.last(), Some(&one_more));
    assert!(!witness.marker().exists(), "the plugin ran");
    assert_eq!(witness.connections(), 0, "a connection was made");
}

/// The merge order: the launch sources, the extra files of the settings, then the
/// files opened in the app in their order. The first file that defines a name wins
/// (against a launch source and against an older opened file), and a row an opened
/// file adds is never the `current-context`, even when the launch sources name it.
#[test]
fn opened_files_come_after_the_launch_sources_and_never_win_a_name() {
    let witness = Witness::new();
    let extra = witness.file(
        "extra.yaml",
        &opened(
            None,
            "c-extra",
            "https://extra.k8s.test:6443",
            &["extra-ctx"],
        ),
    );
    let older = witness.file(
        "older.yaml",
        &opened(
            Some("older-ctx"),
            "c-older",
            "https://older.k8s.test:6443",
            &[TOKEN_CONTEXT, "older-ctx"],
        ),
    );
    let newer = witness.file(
        "newer.yaml",
        &opened(
            None,
            "c-newer",
            "https://newer.k8s.test:6443",
            &["older-ctx", "newer-ctx"],
        ),
    );
    let mut config = witness.config();
    config.settings.extra_kubeconfigs = vec![extra.clone()];
    config.add_kubeconfig_file(&older).expect("older accepted");
    config.add_kubeconfig_file(&newer).expect("newer accepted");
    let list = read_contexts(&config);
    assert_eq!(
        list.files,
        [
            witness.kubeconfig(),
            extra.clone(),
            older.clone(),
            newer.clone()
        ]
    );
    assert_eq!(
        names_of(&list),
        [
            EXEC_CONTEXT,
            TOKEN_CONTEXT,
            "extra-ctx",
            "older-ctx",
            "newer-ctx"
        ]
    );
    let server = |name: &str| {
        list.contexts
            .iter()
            .find(|entry| entry.name == name)
            .map(|entry| entry.server.clone())
            .expect("listed")
    };
    let port = witness.port();
    assert_eq!(server(TOKEN_CONTEXT), format!("127.0.0.1:{port}"));
    assert_eq!(server("older-ctx"), "older.k8s.test:6443");
    assert_eq!(server("newer-ctx"), "newer.k8s.test:6443");
    assert_eq!(
        list.added,
        [
            read_state(&older, &["older-ctx"]),
            read_state(&newer, &["newer-ctx"]),
        ]
    );
    // The current-context is the launch source's, the only row marked.
    assert_eq!(list.current.as_deref(), Some(EXEC_CONTEXT));
    let marked: Vec<&str> = list
        .contexts
        .iter()
        .filter(|entry| entry.kubeconfig_current)
        .map(|entry| entry.name.as_str())
        .collect();
    assert_eq!(marked, [EXEC_CONTEXT]);
    // The launch source names a context only an opened file defines: it is the
    // current-context of the list, yet its row is never marked.
    let main = witness.file(
        "main-older.yaml",
        &witness.kubeconfig_text_with_current(Some("older-ctx")),
    );
    let pointing = LiveConfig {
        kubeconfig_flags: vec![main],
        ..config.clone()
    };
    let list = read_contexts(&pointing);
    assert_eq!(list.current.as_deref(), Some("older-ctx"));
    assert!(list.contexts.iter().all(|entry| !entry.kubeconfig_current));
    assert!(!witness.marker().exists(), "the plugin ran");
    assert_eq!(witness.connections(), 0, "a connection was made");
}

/// A remembered file that is missing, not YAML, a FIFO, a folder, empty, too big,
/// already read at launch or adds no new context never blocks the launch: the rule
/// returns, the launch sources' contexts are listed, each file with its state. When a
/// launch source is broken, each opened file is checked alone.
#[test]
fn a_remembered_file_with_a_problem_never_blocks_the_launch() {
    let witness = Witness::new();
    let preferences = witness.dirs().preferences_file();
    let dir = witness.dir.path();
    let missing = dir.join("missing.yaml");
    let not_yaml = witness.file("not-yaml.yaml", "kd-witness: [unclosed\n  - {");
    let folder = dir.join("folder");
    std::fs::create_dir_all(&folder).expect("a folder");
    let empty = witness.file("empty.yaml", "");
    let big = dir.join("big.yaml");
    let file = std::fs::File::create(&big).expect("create");
    file.set_len(16 * 1024 * 1024 + 1).expect("a sparse file");
    drop(file);
    let shadowed = witness.file(
        "shadowed.yaml",
        &opened(
            None,
            "c-shadow",
            "https://shadow.k8s.test:6443",
            &[TOKEN_CONTEXT],
        ),
    );
    let good = witness.file(
        "good.yaml",
        &opened(None, "c-good", "https://good.k8s.test:6443", &["good-ctx"]),
    );
    let mut files = vec![
        missing.clone(),
        not_yaml.clone(),
        folder.clone(),
        empty.clone(),
        big.clone(),
        witness.kubeconfig(),
        shadowed.clone(),
        good.clone(),
    ];
    #[cfg(unix)]
    let fifo = {
        let fifo = dir.join("fifo.yaml");
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .expect("mkfifo runs");
        assert!(made.success());
        files.insert(2, fifo.clone());
        fifo
    };
    // The launch rule and the list, on a thread: nothing may hold them.
    let plan_in_time = |config: LiveConfig| {
        let (done, wait) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let (choice, decision) = launch::plan(config);
            let list = match &choice {
                HostChoice::NoContext(config) => NoContextHost::start((**config).clone())
                    .context_list()
                    .clone(),
                HostChoice::Live(config) => read_contexts(config),
            };
            let _ = done.send((decision, list));
        });
        wait.recv_timeout(Duration::from_secs(10))
            .expect("the launch returns")
    };
    let code_of = |list: &ContextList, path: &Path| {
        list.added
            .iter()
            .find(|file| file.path == path)
            .map(|file| match &file.state {
                AddedState::Failed { code, params } => {
                    assert_eq!(
                        params.get(param::PATH).map(String::as_str),
                        Some(path.display().to_string().as_str())
                    );
                    assert!(params.values().all(|value| !value.contains("kd-witness")));
                    Ok(*code)
                }
                other => Err(other.clone()),
            })
            .expect("listed")
    };
    for last_context in [None, Some(TOKEN_CONTEXT)] {
        save_preferences(
            &preferences,
            &Preferences {
                last_context: last_context.map(str::to_string),
                kubeconfig_files: files.clone(),
                ..Preferences::default()
            },
        )
        .expect("preferences");
        let (decision, list) = plan_in_time(witness.config());
        let expected = match last_context {
            None => LaunchDecision::Pick {
                reason: PickReason::FirstLaunch,
            },
            Some(_) => LaunchDecision::Open {
                context: EXEC_CONTEXT.to_string(),
                reason: OpenReason::CurrentContext,
            },
        };
        assert_eq!(decision, expected);
        assert_eq!(list.error, None);
        assert_eq!(names_of(&list), [EXEC_CONTEXT, TOKEN_CONTEXT, "good-ctx"]);
        assert_eq!(list.added.len(), files.len());
        assert_eq!(code_of(&list, &missing), Ok(Code::AuthKubeconfigNotFound));
        for path in [&not_yaml, &folder, &big] {
            assert_eq!(
                code_of(&list, path),
                Ok(Code::AuthKubeconfigInvalid),
                "{path:?}"
            );
        }
        #[cfg(unix)]
        assert_eq!(code_of(&list, &fifo), Ok(Code::AuthKubeconfigInvalid));
        assert_eq!(
            code_of(&list, &empty),
            Err(AddedState::Read {
                contexts: Vec::new()
            })
        );
        assert_eq!(
            code_of(&list, &witness.kubeconfig()),
            Err(AddedState::AlreadyRead)
        );
        assert_eq!(
            code_of(&list, &shadowed),
            Err(AddedState::Read {
                contexts: Vec::new()
            })
        );
        assert_eq!(
            code_of(&list, &good),
            Err(AddedState::Read {
                contexts: vec!["good-ctx".to_string()]
            })
        );
        // Only the files read count (the sub-line): the launch source once, then the
        // opened files that read.
        assert_eq!(
            list.files,
            [
                witness.kubeconfig(),
                empty.clone(),
                shadowed.clone(),
                good.clone()
            ]
        );
        // The remembered files stay remembered: the app never writes on its own.
        assert_eq!(load_preferences(&preferences).kubeconfig_files, files);
    }

    // A broken launch source: no list, each opened file checked alone.
    let broken = witness.file("broken-main.yaml", "kd-witness: [unclosed");
    let config = LiveConfig {
        kubeconfig_flags: vec![broken],
        ..witness.config()
    };
    let (decision, list) = plan_in_time(config);
    assert_eq!(
        decision,
        LaunchDecision::Pick {
            reason: PickReason::NoCurrentContext
        }
    );
    assert_eq!(
        list.error.as_ref().map(|(code, _)| *code),
        Some(Code::AuthKubeconfigInvalid)
    );
    assert!(list.contexts.is_empty());
    assert_eq!(code_of(&list, &missing), Ok(Code::AuthKubeconfigNotFound));
    for path in [&not_yaml, &folder, &big] {
        assert_eq!(
            code_of(&list, path),
            Ok(Code::AuthKubeconfigInvalid),
            "{path:?}"
        );
    }
    #[cfg(unix)]
    assert_eq!(code_of(&list, &fifo), Ok(Code::AuthKubeconfigInvalid));
    assert_eq!(code_of(&list, &empty), Ok(Code::AuthKubeconfigNoContexts));
    for path in [witness.kubeconfig(), shadowed, good] {
        assert_eq!(code_of(&list, &path), Err(AddedState::NotRead), "{path:?}");
    }
    assert!(!witness.marker().exists(), "the plugin ran");
    assert_eq!(witness.connections(), 0, "a connection was made");
}

/// The launch rule reads the launch sources only (after the first launch, no flag): an
/// opened file that sets `current-context` while the launch sources set none, the
/// launch sources' `current-context` defined only in an opened file, its user only in an
/// opened file, or defined in both: each decision is the one without the opened files.
/// The first launch shows the picker with remembered files too. `--context` naming a
/// context of an opened file opens it, resolved from that file.
#[test]
fn opened_files_never_change_the_launch_rule() {
    let witness = Witness::new();
    let preferences = witness.dirs().preferences_file();
    let decide = |flags: &[PathBuf], files: &[PathBuf], last: Option<&str>| {
        save_preferences(
            &preferences,
            &Preferences {
                last_context: last.map(str::to_string),
                kubeconfig_files: files.to_vec(),
                ..Preferences::default()
            },
        )
        .expect("preferences");
        let config = LiveConfig {
            kubeconfig_flags: flags.to_vec(),
            ..witness.config()
        };
        launch::plan(config)
    };
    let check =
        |flags: &[PathBuf], files: &[PathBuf], last: Option<&str>, expected: LaunchDecision| {
            let (_, decision) = decide(flags, files, last);
            assert_eq!(decision, expected, "with {files:?}");
            let (_, without) = decide(flags, &[], last);
            assert_eq!(without, expected, "without the opened files");
        };
    let pick = |reason| LaunchDecision::Pick { reason };
    let sets_current = witness.file(
        "sets-current.yaml",
        &opened(
            Some("opened-ctx"),
            "c-opened",
            "https://opened.k8s.test:6443",
            &["opened-ctx"],
        ),
    );
    // No current-context in the launch sources: the opened file's is never taken.
    let none = witness.file("none.yaml", &witness.kubeconfig_text_with_current(None));
    check(
        std::slice::from_ref(&none),
        std::slice::from_ref(&sets_current),
        Some(TOKEN_CONTEXT),
        pick(PickReason::NoCurrentContext),
    );
    // The launch sources name a context only the opened file defines.
    let gone = witness.file(
        "gone.yaml",
        &witness.kubeconfig_text_with_current(Some("opened-ctx")),
    );
    check(
        std::slice::from_ref(&gone),
        std::slice::from_ref(&sets_current),
        Some(TOKEN_CONTEXT),
        pick(PickReason::CurrentGone),
    );
    // Its user entry only in an opened file: its auth is unknown to the rule (a full
    // merge resolves it, and lists it as a token context).
    let port = witness.port();
    let user_elsewhere = witness.file(
        "user-elsewhere.yaml",
        &format!(
            "apiVersion: v1\nkind: Config\ncurrent-context: x\nclusters:\n  - name: here\n    cluster:\n      server: https://127.0.0.1:{port}\ncontexts:\n  - name: x\n    context:\n      cluster: here\n      user: only-opened\n"
        ),
    );
    let user_file = witness.file(
        "user.yaml",
        "apiVersion: v1\nkind: Config\nusers:\n  - name: only-opened\n    user:\n      token: kd-witness-opened-token\n",
    );
    check(
        std::slice::from_ref(&user_elsewhere),
        std::slice::from_ref(&user_file),
        Some(TOKEN_CONTEXT),
        pick(PickReason::CurrentUnsupported),
    );
    let (choice, _) = decide(
        std::slice::from_ref(&user_elsewhere),
        std::slice::from_ref(&user_file),
        Some(TOKEN_CONTEXT),
    );
    let HostChoice::NoContext(merged) = choice else {
        panic!("{choice:?}");
    };
    let list = read_contexts(&merged);
    let x = list
        .contexts
        .iter()
        .find(|entry| entry.name == "x")
        .expect("x listed");
    assert!(x.auth.is_supported(), "{x:?}");
    // Defined in both: the launch source's, opened at once.
    let both = witness.file(
        "both.yaml",
        &opened(
            None,
            "c-both",
            "https://both.k8s.test:6443",
            &[EXEC_CONTEXT, "both-ctx"],
        ),
    );
    let current = LaunchDecision::Open {
        context: EXEC_CONTEXT.to_string(),
        reason: OpenReason::CurrentContext,
    };
    check(
        &[witness.kubeconfig()],
        std::slice::from_ref(&both),
        Some(TOKEN_CONTEXT),
        current,
    );
    let (choice, _) = decide(
        &[witness.kubeconfig()],
        std::slice::from_ref(&both),
        Some(TOKEN_CONTEXT),
    );
    let HostChoice::Live(open) = choice else {
        panic!("{choice:?}");
    };
    let target = super::setup::resolve(
        &super::setup::load(&open).expect("loads"),
        open.context.as_deref(),
        None,
    )
    .expect("resolves");
    assert_eq!(
        target.spec.target.server,
        format!("https://127.0.0.1:{port}")
    );
    assert_eq!(target.spec.user_file, witness.kubeconfig());
    // The first launch: the picker, remembered files or not.
    check(
        &[witness.kubeconfig()],
        &[both.clone(), sets_current.clone()],
        None,
        pick(PickReason::FirstLaunch),
    );
    // `--context` naming a context of an opened file: opened, resolved from that file.
    save_preferences(
        &preferences,
        &Preferences {
            last_context: Some(TOKEN_CONTEXT.to_string()),
            kubeconfig_files: vec![sets_current.clone()],
            ..Preferences::default()
        },
    )
    .expect("preferences");
    let flagged = LiveConfig {
        context: Some("opened-ctx".to_string()),
        ..witness.config()
    };
    let (choice, decision) = launch::plan(flagged);
    assert_eq!(
        decision,
        LaunchDecision::Open {
            context: "opened-ctx".to_string(),
            reason: OpenReason::Flag
        }
    );
    let HostChoice::Live(open) = choice else {
        panic!("{choice:?}");
    };
    let target = super::setup::resolve(
        &super::setup::load(&open).expect("loads"),
        open.context.as_deref(),
        None,
    )
    .expect("resolves");
    assert_eq!(target.name, "opened-ctx");
    assert_eq!(target.spec.target.server, "https://opened.k8s.test:6443");
    assert_eq!(target.spec.user_file, sets_current);
    assert_eq!(target.kubeconfig_files.last(), Some(&sets_current));
    assert!(!witness.marker().exists(), "the plugin ran");
    assert_eq!(witness.connections(), 0, "a connection was made");
}

/// "Forget": the file leaves the preferences and the files of this run, it stays on
/// disk with the same bytes, its rows leave the list. The file of the open context
/// cannot be forgotten (nothing changes); an unknown path changes nothing.
#[test]
fn forget_removes_a_file_from_the_list_and_never_touches_it() {
    let witness = Witness::new();
    let preferences = witness.dirs().preferences_file();
    let a = witness.file(
        "a.yaml",
        &opened(None, "c-a", "https://a.k8s.test:6443", &["a-ctx"]),
    );
    let b = witness.file(
        "b.yaml",
        &opened(None, "c-b", "https://b.k8s.test:6443", &["b-ctx"]),
    );
    let mut config = witness.config();
    config.add_kubeconfig_file(&a).expect("a accepted");
    config.add_kubeconfig_file(&b).expect("b accepted");
    let a_bytes = std::fs::read(&a).expect("read a");
    let list = config.forget_kubeconfig_file(&a);
    assert_eq!(
        load_preferences(&preferences).kubeconfig_files,
        std::slice::from_ref(&b)
    );
    assert_eq!(std::fs::read(&a).expect("a is still there"), a_bytes);
    assert_eq!(names_of(&list), [EXEC_CONTEXT, TOKEN_CONTEXT, "b-ctx"]);
    assert_eq!(list.added, [read_state(&b, &["b-ctx"])]);
    assert_eq!(list, read_contexts(&config));

    // The file of the open context: nothing changes, nothing is written.
    config.context = Some("b-ctx".to_string());
    let before = read_contexts(&config);
    let written = stamp(&preferences);
    assert_eq!(config.forget_kubeconfig_file(&b), before);
    assert_eq!(stamp(&preferences), written);
    assert_eq!(
        load_preferences(&preferences).kubeconfig_files,
        std::slice::from_ref(&b)
    );
    // Another context open: it can.
    config.context = Some(TOKEN_CONTEXT.to_string());
    let list = config.forget_kubeconfig_file(&b);
    assert_eq!(names_of(&list), [EXEC_CONTEXT, TOKEN_CONTEXT]);
    assert!(list.added.is_empty());
    assert!(load_preferences(&preferences).kubeconfig_files.is_empty());
    assert!(b.exists());
    // An unknown path: nothing changes.
    let written = stamp(&preferences);
    let unknown = witness.dir.path().join("unknown.yaml");
    assert_eq!(
        config.forget_kubeconfig_file(&unknown),
        read_contexts(&config)
    );
    assert_eq!(stamp(&preferences), written);
    // Opened again: remembered again, at the end.
    config.add_kubeconfig_file(&b).expect("b again");
    config.add_kubeconfig_file(&a).expect("a again");
    assert_eq!(
        load_preferences(&preferences).kubeconfig_files,
        [b.clone(), a.clone()]
    );
    // A file of this run only (no writer).
    let mut alone = LiveConfig {
        preferences: None,
        ..witness.config()
    };
    let c = witness.file(
        "c.yaml",
        &opened(None, "c-c", "https://c.k8s.test:6443", &["c-ctx"]),
    );
    alone.add_kubeconfig_file(&c).expect("c accepted");
    assert_eq!(alone.added_kubeconfigs, std::slice::from_ref(&c));
    let list = alone.forget_kubeconfig_file(&c);
    assert!(alone.added_kubeconfigs.is_empty());
    assert!(!names_of(&list).contains(&"c-ctx"));
    assert!(c.exists());
    assert!(!witness.marker().exists(), "the plugin ran");
    assert_eq!(witness.connections(), 0, "a connection was made");
}

/// A relaunch after a core panic passes one `--added-kubeconfig` per file opened in the
/// app (a remembered one and one of this run); the relaunched process lists each file
/// and each context once, and its start writes nothing to the preferences.
#[test]
fn a_relaunch_passes_every_opened_file_once_and_writes_nothing() {
    let witness = Witness::new();
    let preferences = witness.dirs().preferences_file();
    let remembered = witness.file(
        "remembered.yaml",
        &opened(None, "c-rem", "https://k8s.test:6443", &["remembered-ctx"]),
    );
    let run_only = witness.file(
        "run-only.yaml",
        &opened(None, "c-run", "https://run.k8s.test:6443", &["run-ctx"]),
    );
    let mut config = witness.config();
    config.add_kubeconfig_file(&remembered).expect("accepted");
    config.added_kubeconfigs.push(run_only.clone());
    if let Some(thread) = config
        .preferences
        .as_ref()
        .and_then(|writer| writer.set_last_context("remembered-ctx"))
    {
        thread.join().expect("written");
    }
    let files = config.added_kubeconfig_files();
    assert_eq!(files, [remembered.clone(), run_only.clone()]);
    let args = CliArgs {
        kubeconfig: config.kubeconfig_flags.clone(),
        context: Some("remembered-ctx".to_string()),
        added_kubeconfigs: files.clone(),
        ..CliArgs::default()
    }
    .relaunch_args(crate::clock::system_now());
    assert_eq!(
        args.iter()
            .filter(|arg| arg.to_str() == Some("--added-kubeconfig"))
            .count(),
        2,
        "{args:?}"
    );
    for file in &files {
        assert_eq!(
            args.iter()
                .filter(|arg| arg.as_os_str() == file.as_os_str())
                .count(),
            1,
            "{args:?}"
        );
    }
    let parsed = match crate::cli::parse(args) {
        Ok(crate::cli::Startup::Run(parsed)) => parsed,
        other => panic!("{other:?}"),
    };
    // As `LiveConfig::from_process` builds it: the flags in `added_kubeconfigs`, the
    // preferences of the same file.
    let mut relaunched = witness.config();
    relaunched.kubeconfig_flags = parsed.kubeconfig.clone();
    relaunched.context = parsed.context.clone();
    relaunched.added_kubeconfigs = parsed.added_kubeconfigs.clone();
    assert_eq!(relaunched.added_kubeconfig_files(), files);
    let written = stamp(&preferences);
    let (choice, decision) = launch::plan(relaunched);
    assert_eq!(
        decision,
        LaunchDecision::Open {
            context: "remembered-ctx".to_string(),
            reason: OpenReason::Flag
        }
    );
    let HostChoice::Live(open) = choice else {
        panic!("{choice:?}");
    };
    let list = read_contexts(&open);
    let names = names_of(&list);
    let unique: BTreeSet<&str> = names.iter().copied().collect();
    assert_eq!(unique.len(), names.len(), "{names:?}");
    assert_eq!(
        names,
        [EXEC_CONTEXT, TOKEN_CONTEXT, "remembered-ctx", "run-ctx"]
    );
    assert_eq!(
        list.added,
        [
            read_state(&remembered, &["remembered-ctx"]),
            read_state(&run_only, &["run-ctx"]),
        ]
    );
    let server = pods_cluster("dev", &[]);
    let host = start_live(*open, &server);
    assert_eq!(
        host.contexts()
            .iter()
            .filter(|entry| entry.current)
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>(),
        ["remembered-ctx"]
    );
    host.shutdown().expect("host stops");
    assert_eq!(
        stamp(&preferences),
        written,
        "the start wrote the preferences"
    );
    let saved = load_preferences(&preferences);
    assert_eq!(saved.last_context.as_deref(), Some("remembered-ctx"));
    assert_eq!(saved.kubeconfig_files, std::slice::from_ref(&remembered));
}

/// A context of a file opened in the app whose exec plugin is approved only for the
/// launch source's user (same command, another file): its pick waits for its own
/// approval, the plugin never runs.
#[test]
fn a_context_of_an_opened_file_still_asks_for_its_plugin_approval() {
    let witness = Witness::new();
    let opened_exec = witness.file(
        "opened-exec.yaml",
        "apiVersion: v1\nkind: Config\ncontexts:\n  - name: opened-exec\n    context:\n      cluster: witness\n      user: opened-plugin-user\nusers:\n  - name: opened-plugin-user\n    user:\n      exec:\n        apiVersion: client.authentication.k8s.io/v1\n        command: kd-marker-plugin\n        interactiveMode: Never\n",
    );
    let mut config = witness.config();
    config.tuning.overview_probe_every = None;
    config.add_kubeconfig_file(&opened_exec).expect("accepted");
    let HostChoice::Live(picked) = launch::pick(&config, "opened-exec") else {
        panic!("a live host");
    };
    let server = pods_cluster("dev", &[]);
    let host = start_live(*picked, &server);
    assert!(
        host.wait_for(STEP, |status| status.connection.approval.is_some()),
        "no approval asked: {:?}",
        host.status().connection
    );
    assert!(matches!(
        host.connection().state,
        ConnectionState::AwaitingApproval { .. }
    ));
    let request = host.connection().approval.expect("approval request");
    assert_eq!(request.plugin, "kd-marker-plugin");
    std::thread::sleep(Duration::from_millis(300));
    assert!(!witness.marker().exists(), "the plugin ran unapproved");
    host.shutdown().expect("host stops");
    assert!(!witness.marker().exists(), "the plugin ran unapproved");
    assert_eq!(witness.connections(), 0, "a connection was made");
}
