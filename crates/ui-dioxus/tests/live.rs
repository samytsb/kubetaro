//! Live mode (rules L1 to L8 of `docs/behaviour.md`), rendered headless
//! with dioxus-ssr.
//!
//! The first tests drive a real [`kd_shell::LiveHost`] on the fixture kubeconfig of
//! kd-shell (`crates/shell/tests/fixtures/live/kubeconfig.yaml`), with the app folders
//! and a fake exec plugin (a shell script) in a temp folder. They never reach the
//! network: the context `kind-s1` authenticates with the plugin, and every story stops
//! before the first API request (approval refused, plugin failed, credentials expired,
//! device code then "Annuler", a plugin found in a folder added in the app then
//! failed). No real kubeconfig is read (`home` is `None`, no `KUBECONFIG`), nothing is
//! written outside the temp folder, and no context is switched for real (the other
//! fixture contexts would need a server).
//!
//! The last tests render fixture statuses for what needs a server: the RBAC limited
//! view, the namespace cap, a plugin timeout, a missing plugin and a cache of another
//! identity.

use std::path::{Path, PathBuf};
use std::time::Duration;

use dioxus::prelude::*;
use kd_api::codes::param;
use kd_api::connection::{
    AccessLimit, AccessLimitReason, ConnectionFailure, ConnectionState, ConnectionStatus,
    IdentityStatus, PluginApprovalRequest,
};
use kd_api::issues::{IssueList, IssueSource};
use kd_api::view::{SectionFreshness, TableId, TableSnapshot};
use kd_api::{Code, Command, ConnectionCommand, Freshness, Kind, Params};
use kd_catalog::Catalog;
use kd_shell::settings::AppDirs;
use kd_shell::{HostChoice, HostStatus, ListProgress, LiveConfig, PluginEnv};
use kd_ui_dioxus::fixture;
use kd_ui_dioxus::keys::open_picker;
use kd_ui_dioxus::source::{Fixture, Source};
use kd_ui_dioxus::state::{Screen, UiState};
use kd_ui_dioxus::ui::{App, AppContext};

/// The longest wait of a step.
const STEP: Duration = Duration::from_secs(30);

/// The fake plugin of the fixture kubeconfig.
const PLUGIN: &str = "kd-fake-plugin";

/// Values the plugin is given or prints that must never be shown.
const WITNESSES: [&str; 3] = [
    "kd-witness-plugin-arg",
    "kd-witness-plugin-env",
    "kd-witness-expired-token",
];

/// A kubeconfig opened in the app: one context `extra-dev`, a token user (never
/// contacted).
const EXTRA_KUBECONFIG: &str = "apiVersion: v1\nkind: Config\nclusters:\n  - name: extra\n    cluster:\n      server: https://extra.k8s.test:6443\ncontexts:\n  - name: extra-dev\n    context:\n      cluster: extra\n      user: extra-user\nusers:\n  - name: extra-user\n    user:\n      token: kd-witness-extra-token\n";

/// The fixture kubeconfig of kd-shell (never contacted: see the module doc).
fn kubeconfig() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../shell/tests/fixtures/live/kubeconfig.yaml")
}

/// A temp folder with the app folders and the fake plugin.
struct Live {
    dir: tempfile::TempDir,
}

impl Live {
    /// Writes `kd-fake-plugin`: it first leaves a marker file (to tell whether it ran),
    /// then runs `body`. Only absolute paths: its PATH is the temp `bin` folder.
    fn new(body: &str) -> Live {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let marker = dir.path().join("plugin-ran");
        let script = format!("#!/bin/sh\n/usr/bin/touch '{}'\n{body}\n", marker.display());
        let plugin = bin.join(PLUGIN);
        std::fs::write(&plugin, script).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&plugin, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        Live { dir }
    }

    /// The live configuration on `kind-s1`, the current context of the fixture.
    fn config(&self) -> LiveConfig {
        let root = self.dir.path();
        let dirs = AppDirs {
            config: root.join("config"),
            data: root.join("data"),
            cache: root.join("cache"),
            logs: root.join("logs"),
        };
        let bin = root.join("bin").display().to_string();
        let mut config = LiveConfig::new(dirs, PluginEnv::Fixed(vec![("PATH".to_string(), bin)]));
        config.kubeconfig_flags = vec![kubeconfig()];
        config.context = Some("kind-s1".to_string());
        config
    }

    /// Starts the live host as `kd-dioxus` does.
    fn start(&self) -> Source {
        Source::start(HostChoice::Live(Box::new(self.config()))).unwrap()
    }

    /// Whether the plugin ran.
    fn plugin_ran(&self) -> bool {
        self.dir.path().join("plugin-ran").exists()
    }
}

/// Renders the app once on `source` with `ui` as the start state, and dumps it as
/// `name` when asked.
fn render_named(source: Source, ui: UiState, name: &str) -> String {
    let html = render(source.clone(), ui);
    fixture::fleet::dump_page(name, &html, &Catalog::french_utc());
    html
}

/// Renders the app once on `source` with `ui` as the start state.
fn render(source: Source, ui: UiState) -> String {
    let context = AppContext {
        source,
        catalog: Catalog::french_utc(),
        preferences: None,
        initial: ui,
        downloads: None,
    };
    let mut dom = VirtualDom::new(App).with_root_context(context);
    dom.rebuild_in_place();
    // The catalog puts a no-break space before `:` and `?` (French); the assertions
    // below are easier to read with plain spaces and apostrophes.
    // The page escapes apostrophes.
    let html = dioxus_ssr::render(&dom)
        .replace('\u{a0}', " ")
        .replace("&#39;", "'");
    // Every word comes from the catalog (rule L7): no raw key of live mode is shown.
    for prefix in [
        "connection.",
        "approval.",
        "access.",
        "identity.",
        "relogin.",
        "auth_kind.",
        "action.",
    ] {
        assert!(
            !html.contains(&format!(">{prefix}")) && !html.contains(&format!("\"{prefix}")),
            "a raw {prefix}* key is shown"
        );
    }
    html
}

/// Waits for a connection state.
fn wait(source: &Source, what: &str, mut ready: impl FnMut(&HostStatus) -> bool) {
    assert!(
        source.wait_for(STEP, &mut ready),
        "{what}: {:?}",
        source.frame().status.connection
    );
}

/// The approval the host asks for.
fn approval(source: &Source) -> PluginApprovalRequest {
    wait(source, "no approval asked", |status| {
        status.connection.approval.is_some()
    });
    source.frame().status.connection.approval.clone().unwrap()
}

/// Approves the plugin, as the "Approuver et se connecter" button does.
fn approve(source: &Source) -> UiState {
    let request = approval(source);
    source
        .answer(ConnectionCommand::ApprovePlugin {
            fingerprint: request.fingerprint.clone(),
        })
        .unwrap();
    let mut ui = UiState::default();
    ui.live.answered_approval = Some(request.fingerprint);
    ui
}

/// The failure code of the connection, once it failed.
fn failed_with(status: &HostStatus) -> Option<Code> {
    match &status.connection.state {
        ConnectionState::Failed { failure } => Some(failure.code),
        _ => None,
    }
}

fn assert_no_witness(html: &str) {
    for witness in WITNESSES {
        assert!(!html.contains(witness), "{witness} is shown");
    }
}

#[test]
fn the_picker_lists_the_real_contexts_of_the_kubeconfig() {
    let live = Live::new("exit 1");
    let source = live.start();
    approval(&source);
    let frame = source.frame();
    let mut ui = UiState::default();
    let highlighted = kd_ui_dioxus::picker::default_highlight(&frame.contexts);
    assert_eq!(highlighted.as_deref(), Some("kind-s1"));
    let _ = open_picker(&mut ui, highlighted);
    let html = render(source.clone(), ui);

    // Name in mono, server host, auth type, last opened, from the merged kubeconfig.
    for name in [
        "kind-s1",
        "token-context",
        "arn:aws:eks:eu-west-1:123456789012:cluster/payments",
        "legacy-oidc",
    ] {
        assert!(html.contains(&format!(">{name}<")), "{name} is listed");
    }
    assert!(html.contains(">k8s.test:6443<"));
    assert!(html.contains(">other.k8s.test:443<"));
    assert!(html.contains(">exec · kd-fake-plugin<"));
    assert!(html.contains(">jeton<"));
    assert!(html.contains(">oidc · non pris en charge<"));
    // The open context was opened now, even before its first session wrote a cache.
    assert_eq!(html.matches("class=\"rc\">jamais<").count(), 2);
    assert_eq!(html.matches("class=\"rc\">aujourd'hui<").count(), 1);
    assert_eq!(html.matches("class=\"rc\">—<").count(), 1);
    let recent = html.find(">Récents<").expect("the Recent group");
    let others = html.find(">Autres<").expect("the Others group");
    let open_row = html
        .find("class=\"cn\" title=\"kind-s1\"")
        .expect("the open row");
    assert!(recent < open_row && open_row < others, "{html}");
    let file = kubeconfig().display().to_string();
    assert!(
        html.contains(&format!(
            "4 contextes dans <span class=\"mono\">{file}</span>."
        )),
        "{html}"
    );
    assert!(html.contains("<span class=\"mono\">kind-s1</span> est ouvert."));
    // The open context has its chip (and the kubeconfig's current-context its own),
    // the oidc one is greyed.
    assert_eq!(html.matches("class=\"chip open\"").count(), 1);
    assert_eq!(html.matches(">current-context<").count(), 1);
    assert_eq!(html.matches("aria-disabled=\"true\"").count(), 1);
    // The open picker comes over the pending approval.
    assert!(!html.contains("dialog approval"));
    // The context switcher shows the context of the live host.
    assert!(html.contains("<span class=\"name\">kind-s1</span>"));
    assert_no_witness(&html);
    // A plugin waiting for its approval is a dialog: picking another context asks
    // first, and the confirmation shows the picked row.
    let mut ui = UiState::default();
    let picked = frame
        .contexts
        .iter()
        .find(|context| context.name == "token-context");
    let choice = kd_ui_dioxus::live::choose_context(&mut ui, picked, true);
    assert_eq!(
        choice,
        kd_ui_dioxus::live::ContextChoice::Confirm("token-context".to_string())
    );
    let html = render_named(source.clone(), ui, "live-confirm-switch");
    assert!(html.contains("dialog confirm-switch"));
    assert!(html.contains(">token-context<"));
    assert!(html.contains(">Ouvrir<") && html.contains(">Annuler<"));
    assert!(
        !html.contains("dialog approval"),
        "one dialog at a time, the confirmation first"
    );
    assert!(!live.plugin_ran());
}

#[test]
fn a_start_without_a_context_runs_nothing_until_a_pick() {
    let live = Live::new("exit 1");
    let mut config = live.config();
    // No `--context` and nothing opened before (first launch): the kubeconfig's
    // current context (`kind-s1`) is not opened.
    config.context = None;
    let preferences = config.dirs.preferences_file();
    config.preferences = Some(kd_shell::settings::PreferencesWriter::new(
        preferences.clone(),
    ));
    let (choice, decision) = kd_shell::launch::plan(config);
    assert_eq!(decision.context(), None);
    let source = Source::start(choice).unwrap();
    let frame = source.frame();
    assert_eq!(frame.status.phase, kd_shell::HostPhase::NoContext);
    assert_eq!(frame.status.connection.context, None);
    assert_eq!(frame.context_name(), None);
    assert_eq!(frame.kubeconfig.files.len(), 1);
    assert_eq!(frame.contexts.len(), 4);
    assert!(frame.contexts.iter().all(|context| !context.current));
    let marked: Vec<&str> = frame
        .contexts
        .iter()
        .filter(|context| context.kubeconfig_current)
        .map(|context| context.name.as_str())
        .collect();
    assert_eq!(marked, ["kind-s1"]);
    let filter = Command::SetFilter {
        table: kd_api::view::TableId::Pods,
        text: "api".to_string(),
        words: Default::default(),
    };
    assert!(
        source
            .send(frame.generation_for(kd_api::view::TableId::Pods), filter)
            .is_err()
    );
    std::thread::sleep(Duration::from_millis(200));
    assert!(source.drain_events().is_empty());
    assert!(!live.plugin_ran());
    assert!(!preferences.exists(), "nothing written before a pick");

    // A kubeconfig file opened in the app (remembered at once, the first launch not
    // over), then a refused one.
    let extra = live.dir.path().join("extra.yaml");
    std::fs::write(&extra, EXTRA_KUBECONFIG).unwrap();
    source.add_kubeconfig_file(&extra).unwrap();
    let remembered = kd_shell::settings::load_preferences(&preferences);
    assert_eq!(remembered.kubeconfig_files, std::slice::from_ref(&extra));
    assert_eq!(remembered.last_context, None);
    let frame = source.frame();
    assert_eq!(frame.kubeconfig.files.len(), 2);
    assert_eq!(frame.kubeconfig.added.len(), 1);
    assert_eq!(
        frame.contexts.last().map(|context| context.name.as_str()),
        Some("extra-dev")
    );
    let (code, params) = source
        .add_kubeconfig_file(&live.dir.path().join("missing.yaml"))
        .unwrap_err();
    assert_eq!(code, Code::AuthKubeconfigNotFound);
    assert!(params[param::PATH].ends_with("missing.yaml"));
    assert_eq!(source.frame().contexts.len(), 5);

    // The pick: the host of `--context kind-s1`, saved as the last context first. Its
    // plugin waits for its approval: it never runs unapproved.
    source.switch_context("kind-s1").unwrap();
    assert_eq!(
        kd_shell::settings::load_preferences(&preferences)
            .last_context
            .as_deref(),
        Some("kind-s1")
    );
    approval(&source);
    let frame = source.frame();
    assert_ne!(frame.status.phase, kd_shell::HostPhase::NoContext);
    assert_eq!(frame.context_name(), Some("kind-s1"));
    let current: Vec<&str> = frame
        .contexts
        .iter()
        .filter(|context| context.current)
        .map(|context| context.name.as_str())
        .collect();
    assert_eq!(current, ["kind-s1"]);
    // The added file carries over to the picked host.
    assert_eq!(frame.contexts.len(), 5);
    assert_eq!(source.added_kubeconfigs(), std::slice::from_ref(&extra));
    assert!(
        frame
            .contexts
            .iter()
            .any(|context| context.name == "extra-dev")
    );
    assert!(!live.plugin_ran());
}

#[test]
fn a_refused_plugin_never_runs_and_the_app_stays_offline() {
    let live = Live::new("exit 0");
    let source = live.start();
    let request = approval(&source);
    assert_eq!(request.plugin, PLUGIN);
    assert!(request.program.ends_with("/bin/kd-fake-plugin"));

    // The approval dialog: plugin, program and kubeconfig file; never args or env.
    let html = render_named(source.clone(), UiState::default(), "live-approval");
    assert!(html.contains("dialog approval"));
    assert!(html.contains(">Lancer le plugin d'authentification ?<"));
    assert!(html.contains("kd-fake-plugin va s'exécuter pour se connecter à kind-s1"));
    assert!(html.contains(&format!(">{}<", request.program)));
    assert!(html.contains("kubeconfig.yaml<"));
    assert!(html.contains(">Approuver et se connecter<"));
    assert!(html.contains(">Ne pas lancer<"));
    assert!(html.contains("Le plugin kd-fake-plugin attend votre approbation (kind-s1)"));
    // Under the scrim the window is inert, so Tab cannot reach it: the main panel, the
    // entries of the sidebar and its foot; the context switcher and the language
    // button stay usable (rule L4).
    assert!(
        html.contains(r#"class="main triage on-slab" inert="true""#),
        "{html}"
    );
    assert!(
        html.contains(r#"class="side-nav" tabindex="0" inert="true""#),
        "{html}"
    );
    assert!(html.contains(r#"class="conn" inert="true""#), "{html}");
    for usable in [r#"class="ctx""#, r#"class="lang-btn""#] {
        let start = html.find(usable).expect("usable over the dialog");
        let tag = &html[start..start + html[start..].find('>').unwrap_or_default()];
        assert!(!tag.contains("inert"), "{tag}");
    }
    assert_no_witness(&html);

    // "Ne pas lancer": nothing runs, the cache stays, "Réessayer" asks again.
    source
        .answer(ConnectionCommand::RejectPlugin {
            fingerprint: request.fingerprint.clone(),
        })
        .unwrap();
    wait(&source, "not refused", |status| {
        failed_with(status) == Some(Code::AuthPluginNotApproved)
    });
    let mut ui = UiState::default();
    ui.live.answered_approval = Some(request.fingerprint);
    let html = render(source.clone(), ui);
    assert!(!html.contains("dialog approval"));
    assert!(
        !html.contains("inert"),
        "nothing is inert once the dialog is closed"
    );
    assert!(html.contains(">Plugin kd-fake-plugin non lancé : l'app reste hors ligne<"));
    assert!(html.contains(">Réessayer<"));
    assert!(html.contains("Hors ligne · échec de connexion à kind-s1"));
    assert!(!live.plugin_ran(), "a refused plugin never runs");
}

#[test]
fn a_refused_plugin_is_asked_again_after_retry() {
    let live = Live::new("echo 'kd-fake: no session for the test cluster' >&2\nexit 3");
    let source = live.start();
    let request = approval(&source);

    // "Ne pas lancer", as the dialog answers: the answer closes the dialog at once.
    source
        .answer(ConnectionCommand::RejectPlugin {
            fingerprint: request.fingerprint.clone(),
        })
        .unwrap();
    let mut ui = UiState::default();
    ui.live.answered_approval = Some(request.fingerprint.clone());
    wait(&source, "not refused", |status| {
        failed_with(status) == Some(Code::AuthPluginNotApproved)
    });

    // The frame of the failure no longer carries the request: the frame reconcile of
    // the app forgets the answer.
    let frame = source.frame();
    assert_eq!(frame.status.connection.approval, None);
    kd_ui_dioxus::live::forget_answered_approval(&mut ui, &frame);
    assert_eq!(ui.live.answered_approval, None);
    let html = render(source.clone(), ui.clone());
    assert!(!html.contains("dialog approval"));
    assert!(html.contains(">Réessayer<"));

    // "Réessayer": the host asks again with the same fingerprint, and the dialog shows
    // again.
    source.answer(ConnectionCommand::Retry).unwrap();
    let again = approval(&source);
    assert_eq!(again.fingerprint, request.fingerprint);
    let frame = source.frame();
    kd_ui_dioxus::live::forget_answered_approval(&mut ui, &frame);
    assert_eq!(
        kd_ui_dioxus::live::approval_to_show(&ui, &frame),
        Some(again)
    );
    let html = render(source.clone(), ui);
    assert!(html.contains("dialog approval"), "{html}");
    assert!(html.contains(">Approuver et se connecter<"));
    assert!(html.contains("Le plugin kd-fake-plugin attend votre approbation (kind-s1)"));
    assert_no_witness(&html);
    assert!(!live.plugin_ran(), "nothing runs before the approval");

    // "Approuver et se connecter": the plugin runs.
    let ui = approve(&source);
    wait(&source, "the plugin did not fail", |status| {
        failed_with(status) == Some(Code::AuthPluginFailed)
    });
    assert!(live.plugin_ran(), "the approved plugin ran");
    let html = render(source.clone(), ui);
    assert!(!html.contains("dialog approval"), "the dialog is gone");
    assert!(html.contains("Le plugin kd-fake-plugin a échoué (code de sortie 3)"));
}

#[test]
fn a_relaunched_window_shows_the_restart_from_its_first_render() {
    let live = Live::new("exit 0");
    let report = "/tmp/kd-logs/panic-20261116T220000Z.txt";
    let notice = (
        Code::GenericEngineRestarted,
        params(&[(param::PATH, report)]),
    );
    let choice = HostChoice::Live(Box::new(live.config()));
    let source = Source::start_with_notice(choice, Some(notice.clone())).unwrap();
    assert_eq!(source.initial_data().notices, vec![notice]);
    assert!(!source.core_stopped(), "a running host has not stopped");
    let html = render_named(source, UiState::default(), "live-restarted");
    assert!(
        html.contains(&format!("Le moteur a redémarré · rapport : {report}")),
        "{html}"
    );
}

#[test]
fn after_too_many_restarts_the_window_opens_offline_without_a_host() {
    let live = Live::new("exit 0");
    let notice = (Code::GenericEngineOffline, params(&[(param::COUNT, "3")]));
    let source = Source::offline(&live.config(), notice, 1_800_000_000_000);
    assert!(source.notifier().is_none(), "no host runs");
    assert!(!source.core_stopped());
    let html = render_named(source, UiState::default(), "live-offline-restarts");
    assert!(
        html.contains("Le moteur a redémarré 3 fois en 10 min : l'app reste hors ligne"),
        "{html}"
    );
    assert!(html.contains(">Relancer l'app<"), "{html}");
    assert!(html.contains("kind-s1"));
    assert!(!live.plugin_ran(), "offline: no plugin runs");
}

/// "Ajouter un dossier…" through the live host: the plugin is only in a folder outside
/// the PATH; once that folder is added, the approval asks for the program found there,
/// and the plugin runs only once approved (then fails before any request).
#[test]
fn a_folder_added_for_a_missing_plugin_asks_its_approval_first() {
    let live = Live::new("echo 'kd-fake: no session for the test cluster' >&2\nexit 3");
    let tools = live.dir.path().join("tools");
    std::fs::create_dir_all(&tools).unwrap();
    std::fs::rename(live.dir.path().join("bin").join(PLUGIN), tools.join(PLUGIN)).unwrap();
    let mut config = live.config();
    let preferences = config.dirs.preferences_file();
    config.preferences = Some(kd_shell::settings::PreferencesWriter::new(
        preferences.clone(),
    ));
    let source = Source::start(HostChoice::Live(Box::new(config))).unwrap();
    wait(&source, "the plugin was found", |status| {
        failed_with(status) == Some(Code::AuthPluginNotFound)
    });
    let html = render(source.clone(), UiState::default());
    let add_folder = html
        .split("<button")
        .find(|button| button.contains(">Ajouter un dossier…<"))
        .unwrap();
    assert!(!add_folder.contains("disabled"), "{add_folder}");

    // The folder picked: remembered, then the host tries again at once.
    source.add_plugin_folder(&tools).unwrap();
    assert_eq!(
        kd_shell::settings::load_preferences(&preferences).plugin_folders,
        vec![tools.clone()]
    );
    let request = approval(&source);
    assert_eq!(PathBuf::from(&request.program), tools.join(PLUGIN));
    assert!(!live.plugin_ran(), "nothing ran before the approval");
    let ui = approve(&source);
    wait(&source, "the plugin did not fail", |status| {
        failed_with(status) == Some(Code::AuthPluginFailed)
    });
    assert!(live.plugin_ran(), "the approved plugin ran");
    let html = render(source, ui);
    assert!(html.contains("Le plugin kd-fake-plugin a échoué (code de sortie 3)"));
    assert_no_witness(&html);
}

#[test]
fn an_approved_plugin_runs_and_its_failure_is_shown_with_its_output() {
    let live = Live::new("echo 'kd-fake: no session for the test cluster' >&2\nexit 3");
    let source = live.start();
    let ui = approve(&source);
    wait(&source, "the plugin did not fail", |status| {
        failed_with(status) == Some(Code::AuthPluginFailed)
    });
    assert!(live.plugin_ran(), "the approved plugin ran");
    let html = render(source.clone(), ui);
    assert!(!html.contains("dialog approval"), "the dialog is gone");
    assert!(html.contains("banner critical"));
    assert!(html.contains("Le plugin kd-fake-plugin a échoué (code de sortie 3)"));
    assert!(html.contains(">Sortie du plugin<"));
    assert!(html.contains("kd-fake: no session for the test cluster"));
    assert!(html.contains(">Réessayer<"));
    assert!(html.contains(">auth.plugin_failed<"));
    assert_no_witness(&html);
}

#[test]
fn the_device_code_and_the_url_are_shown_live_with_cancel() {
    let live = Live::new(
        "echo 'To sign in, use a web browser to open the page https://login.example.test/device and enter the code WDJB-MJHT to authenticate.' >&2\nexec /bin/sleep 60",
    );
    let source = live.start();
    let ui = approve(&source);
    wait(&source, "no device code", |status| {
        matches!(
            &status.connection.state,
            ConnectionState::Interactive {
                device_code: Some(_),
                url: Some(_),
                ..
            }
        )
    });
    let html = render_named(source.clone(), ui.clone(), "live-device-code");
    assert!(html.contains("banner info"));
    assert!(html.contains("Code : <code class=\"selectable\">WDJB-MJHT</code>"));
    assert!(html.contains("href=\"https://login.example.test/device\""));
    assert!(html.contains(">Ouvrir https://login.example.test/device<"));
    assert!(html.contains(
        "Connexion à kind-s1 : ouvrez https://login.example.test/device et saisissez le code WDJB-MJHT"
    ));
    // "Annuler" in the banner and next to the sentence of the sidebar foot.
    assert_eq!(html.matches(">Annuler<").count(), 2);

    // "Annuler" kills the plugin; the app stays on its cache.
    source.answer(ConnectionCommand::Cancel).unwrap();
    wait(&source, "not cancelled", |status| {
        failed_with(status).is_some()
    });
    let html = render(source.clone(), ui);
    assert_eq!(
        failed_with(&source.frame().status),
        Some(Code::AuthPluginCancelled)
    );
    assert!(
        !html.contains("Code : <code"),
        "the device code goes with the plugin"
    );
    assert!(html.contains("Connexion annulée (kd-fake-plugin)"));
    assert!(html.contains(">Réessayer<"));
}

#[test]
fn expired_credentials_show_the_command_to_run_again() {
    let live = Live::new(
        "echo '{\"apiVersion\":\"client.authentication.k8s.io/v1\",\"kind\":\"ExecCredential\",\"status\":{\"token\":\"kd-witness-expired-token\",\"expirationTimestamp\":\"2000-01-01T00:00:00Z\"}}'",
    );
    let source = live.start();
    let ui = approve(&source);
    wait(&source, "not expired", |status| {
        failed_with(status) == Some(Code::AuthCredentialsExpired)
    });
    let html = render_named(source.clone(), ui, "live-expired");
    assert!(html.contains("Les identifiants de kind-s1 ont expiré (kd-fake-plugin)"));
    assert!(html.contains(
        "Commande à relancer : <code id=\"kd-banner-command\" class=\"selectable\">kd-fake-plugin</code>"
    ));
    assert!(html.contains(">Copier la commande<"));
    assert!(html.contains("Relancer kd-fake-plugin dans un terminal, puis réessayer"));
    assert!(html.contains(">Réessayer<"));
    assert_no_witness(&html);
}

// ---------------------------------------------------------------- fixture statuses

/// The screen 2 fixture with `connection`.
fn fixture_with(connection: ConnectionStatus) -> Fixture {
    let mut fixture = fixture::screen_two();
    fixture.status.connection = connection;
    fixture
}

fn connected() -> ConnectionStatus {
    ConnectionStatus {
        context: Some("kind-kwok-bench".to_string()),
        state: ConnectionState::Connected,
        identity: IdentityStatus::Confirmed {
            user: "kind-admin".to_string(),
            groups: vec!["system:masters".to_string()],
        },
        ..ConnectionStatus::default()
    }
}

fn params(values: &[(&str, &str)]) -> Params {
    values
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect()
}

fn failed(failure: ConnectionFailure) -> ConnectionStatus {
    ConnectionStatus {
        state: ConnectionState::Failed { failure },
        ..connected()
    }
}

#[test]
fn a_limited_view_says_so_above_the_table() {
    let mut connection = connected();
    connection.limits = vec![
        AccessLimit {
            kind: Kind::Pod,
            reason: AccessLimitReason::Rights {
                namespaces: vec![
                    "payments".to_string(),
                    "batch".to_string(),
                    "web".to_string(),
                ],
                code: Code::RbacForbidden,
                params: params(&[
                    ("kind", "Pod"),
                    ("verb", "list"),
                    ("resource", "pods"),
                    ("user", "kind-admin"),
                ]),
                can_i: Some("kubectl auth can-i list pods --all-namespaces".to_string()),
            },
        },
        AccessLimit {
            kind: Kind::Pod,
            reason: AccessLimitReason::NamespaceCap {
                tracked: 50,
                total: 83,
                untracked: vec!["late".to_string()],
            },
        },
        AccessLimit {
            kind: Kind::ExternalSecret,
            reason: AccessLimitReason::Unreadable {
                code: Code::RbacForbidden,
                params: params(&[("kind", "ExternalSecret")]),
                can_i: None,
            },
        },
    ];
    let html = render_named(
        Source::fixture(fixture_with(connection.clone())),
        UiState::default(),
        "live-limited",
    );
    assert!(html.contains("<b>Vue limitée à 3 namespaces (droits)</b>"));
    assert!(html.contains("Accès refusé (403) : list pods sur tout le cluster pour kind-admin"));
    assert!(html.contains(">kubectl auth can-i list pods --all-namespaces<"));
    assert!(html.contains(">à demander à un admin<"));
    assert!(html.contains("<b>50 namespaces sur 83 (plafond)</b>"));
    // "Choisir…" opens the popover of the namespace token: enabled.
    assert!(html.contains(">Choisir…<"));
    assert!(!html.contains("disabled=true>Choisir…<") && !html.contains("disabled>Choisir…<"));
    // The line of another kind stays on its own table.
    assert!(!html.contains("non lisible"));
    assert!(!html.contains("banner"), "a limited view is not a banner");

    let ui = UiState {
        screen: Screen::ExternalSecrets,
        ..UiState::default()
    };
    let html = render(Source::fixture(fixture_with(connection)), ui);
    assert!(html.contains("<b>non lisible : droits insuffisants</b>"));
    assert!(!html.contains("Vue limitée"));
}

/// Refused in every namespace, the Pods are not known, not even that there is none: no count, no
/// "no Pod" and no row to come, as the other lists (V1).
#[test]
fn a_list_of_its_own_that_is_refused_everywhere_counts_nothing() {
    let unreadable = |kind: Kind| AccessLimit {
        kind,
        reason: AccessLimitReason::Unreadable {
            code: Code::RbacForbidden,
            params: params(&[("kind", kind.as_str())]),
            can_i: None,
        },
    };
    let page = |limits: Vec<AccessLimit>, screen: Screen, keep: bool| {
        let mut fixture = fixture_with(ConnectionStatus {
            limits,
            ..connected()
        });
        fixture.status.lists.clear();
        if !keep {
            fixture.pods = TableSnapshot::empty(TableId::Pods).into();
            fixture.external_secrets = TableSnapshot::empty(TableId::ExternalSecrets).into();
        }
        let ui = UiState {
            screen,
            ..UiState::default()
        };
        render(Source::fixture(fixture), ui)
    };
    for (kind, screen, title, nothing) in [
        (Kind::Pod, Screen::Pods, "Pods", "Aucun Pod"),
        (
            Kind::ExternalSecret,
            Screen::ExternalSecrets,
            "External Secrets",
            "Aucun ExternalSecret",
        ),
    ] {
        let counted = format!("<h1>{title}</h1><span class=\"count\"");
        let html = page(Vec::new(), screen, false);
        assert!(html.contains(&counted) && html.contains(nothing), "{title}");
        assert!(html.contains("class=\"thead grid\""), "{title}");

        let html = page(vec![unreadable(kind)], screen, false);
        assert!(html.contains("<b>non lisible : droits insuffisants</b>"));
        assert!(html.contains("<span class=\"n\">En échec</span>"));
        for wrong in [
            counted.as_str(),
            nothing,
            "class=\"ghosts",
            "<span class=\"c\">0</span>",
            "class=\"thead grid\"",
            "Sélectionner toutes les lignes affichées",
        ] {
            assert!(!html.contains(wrong), "{title}: {wrong}");
        }
        // What was read before stays, with its count.
        let html = page(vec![unreadable(kind)], screen, true);
        assert!(html.contains(&counted), "{title}");
    }
}

/// The first list of a kind failed, but was not refused: what the cluster holds is not known
/// either, and nothing is being read (V1).
#[test]
fn a_list_of_its_own_that_failed_from_the_start_counts_nothing() {
    let page = |kind: Kind, screen: Screen, unanswered: bool, sections: &[Freshness]| {
        let mut fixture = fixture_with(connected());
        // It stopped before its end.
        fixture.status.lists = vec![ListProgress {
            kind,
            namespace: None,
            received: 0,
            expected: 0,
            done: false,
        }];
        let sections: Vec<SectionFreshness> = sections
            .iter()
            .map(|freshness| SectionFreshness {
                kind,
                namespace: None,
                freshness: freshness.clone(),
                undecoded: 0,
            })
            .collect();
        let mut pods = TableSnapshot::empty(TableId::Pods);
        pods.sections = sections.clone();
        fixture.pods = pods.into();
        let mut external_secrets = TableSnapshot::empty(TableId::ExternalSecrets);
        external_secrets.sections = sections;
        fixture.external_secrets = external_secrets.into();
        let source = match kind {
            Kind::Pod => IssueSource::Pods,
            _ => IssueSource::ExternalSecrets,
        };
        let mut issues = IssueList::empty(fixture::NOW);
        issues.failed = vec![source];
        issues.unanswered = unanswered.then_some(source).into_iter().collect();
        fixture.data.issues = Some(Box::new(issues));
        let ui = UiState {
            screen,
            ..UiState::default()
        };
        render(Source::fixture(fixture), ui)
    };
    let refused = Freshness::Forbidden { at: fixture::NOW };
    for (kind, screen, title, said, nothing) in [
        (
            Kind::Pod,
            Screen::Pods,
            "Pods",
            ">Impossible de lire les Pods<",
            "Aucun Pod",
        ),
        (
            Kind::ExternalSecret,
            Screen::ExternalSecrets,
            "External Secrets",
            ">Impossible de lire les ExternalSecrets<",
            "Aucun ExternalSecret",
        ),
    ] {
        let counted = format!("<h1>{title}</h1><span class=\"count\"");
        // The whole list was refused, and the one of a namespace failed; or there is one list.
        for sections in [
            &[Freshness::Untracked][..],
            &[refused.clone(), Freshness::Untracked],
        ] {
            let html = page(kind, screen, false, sections);
            assert!(html.contains(said), "{title}: {html}");
            for wrong in [
                counted.as_str(),
                nothing,
                "Chargement des",
                "class=\"ghosts",
                "<span class=\"c\">0</span>",
                "class=\"thead grid\"",
            ] {
                assert!(!html.contains(wrong), "{title}: {wrong}");
            }
        }
        // Another namespace has not answered yet, or one was read: the list says so.
        assert!(!page(kind, screen, true, &[Freshness::Untracked]).contains(said));
        let read = page(
            kind,
            screen,
            false,
            &[Freshness::Untracked, Freshness::Live],
        );
        assert!(!read.contains(said) && read.contains(&counted), "{title}");
    }
}

/// A failure whose re-login command the host knows (`login_in_terminal`).
fn aws_timeout(in_terminal: bool) -> ConnectionFailure {
    let mut failure = ConnectionFailure::new(
        Code::AuthPluginTimeout,
        params(&[(param::PLUGIN, "aws"), ("seconds", "30")]),
    );
    failure.relogin_command = Some("aws sso login --profile dev".to_string());
    failure.login_in_terminal = in_terminal;
    failure.params.insert(
        param::COMMAND.to_string(),
        "aws sso login --profile dev".to_string(),
    );
    failure
}

#[test]
fn a_plugin_timeout_offers_retry_and_the_terminal() {
    let html = render(
        Source::fixture(fixture_with(failed(aws_timeout(true)))),
        UiState::default(),
    );
    assert!(html.contains(">Le plugin aws n'a pas répondu en 30 s<"));
    assert!(html.contains(">Réessayer<"));
    assert!(html.contains(">aws sso login --profile dev<"));
    let terminal = html
        .split("<button")
        .find(|button| button.contains(">Lancer dans un terminal<"))
        .unwrap();
    assert!(!terminal.contains("disabled"), "enabled: {terminal}");
    assert!(
        !html.contains("Ouvert dans"),
        "no note before a terminal opened"
    );

    // Once the host opened it: the note next to the button.
    let mut fixture = fixture_with(failed(aws_timeout(true)));
    fixture.data.login_opened = Some("Terminal".to_string());
    let html = render(Source::fixture(fixture), UiState::default());
    assert!(
        html.contains("<span class=\"copied\" role=\"status\">Ouvert dans Terminal</span>"),
        "{html}"
    );

    // The bare name of an unknown plugin: no button at all.
    let mut unknown = aws_timeout(false);
    unknown.relogin_command = Some("tsh".to_string());
    let html = render(
        Source::fixture(fixture_with(failed(unknown))),
        UiState::default(),
    );
    assert!(html.contains(">Réessayer<"));
    assert!(!html.contains("Lancer dans un terminal"));
}

#[test]
fn a_missing_plugin_names_the_path_read_and_offers_retry() {
    let mut failure = ConnectionFailure::new(
        Code::AuthPluginNotFound,
        params(&[
            (param::PLUGIN, "kubelogin"),
            (param::PATH, "zsh -il (0.4 s)"),
        ]),
    );
    failure.install_hint = Some("brew install Azure/kubelogin/kubelogin".to_string());
    let html = render(
        Source::fixture(fixture_with(failed(failure))),
        UiState::default(),
    );
    assert!(html.contains("kubelogin introuvable · PATH lu via zsh -il (0.4 s)"));
    assert!(html.contains("Installation : brew install Azure/kubelogin/kubelogin"));
    assert!(html.contains(">Réessayer<"));
    let add_folder = html
        .split("<button")
        .find(|button| button.contains(">Ajouter un dossier…<"))
        .unwrap();
    assert!(
        !add_folder.contains("disabled"),
        "\"Ajouter un dossier…\" is enabled: {add_folder}"
    );
}

#[test]
fn a_cache_of_another_identity_is_hidden_and_said() {
    let connection = ConnectionStatus {
        identity: IdentityStatus::Different {
            user: "bob".to_string(),
            groups: Vec::new(),
        },
        ..connected()
    };
    let html = render(
        Source::fixture(fixture_with(connection)),
        UiState::default(),
    );
    assert!(html.contains("banner warning"));
    // One banner at most (rule L6), at the top of the main panel, under the main bar.
    assert_eq!(html.matches("<section class=\"banner").count(), 1);
    let main = html
        .find("<div class=\"main triage on-slab\"")
        .expect("the main panel");
    let bar = html
        .find("<header class=\"mainbar on-air\"")
        .expect("the main bar");
    let banner = html.find("<section class=\"banner").expect("the banner");
    let screen = html.find("class=\"cols\"").expect("the screen");
    assert!(main < bar && bar < banner && banner < screen);
    assert!(html.contains("Cache d'une autre identité masqué · données affichées : celles de bob"));
    let delete = html
        .split("<button")
        .find(|button| button.contains(">Supprimer ce cache<"))
        .unwrap();
    assert!(delete.contains("disabled"), "live mode writes nothing");
}

#[test]
fn the_sidebar_foot_follows_the_connection() {
    let connecting = ConnectionStatus {
        state: ConnectionState::Connecting {
            plugin: Some("aws".to_string()),
            stderr_tail: Vec::new(),
        },
        ..connected()
    };
    let html = render_named(
        Source::fixture(fixture_with(connecting)),
        UiState::default(),
        "live-connecting",
    );
    assert!(html.contains(">Connexion à kind-kwok-bench… (aws)<"));
    // "Annuler" has a line of its own under the state, which shrinks first (rule L3).
    assert!(html.contains(
        "<span class=\"conn-act\"><button class=\"link-btn\" type=\"button\">Annuler</button>"
    ));
    assert!(
        !html.contains("banner"),
        "connecting is in the sidebar foot only"
    );
    // Not live yet: the main bar says so.
    assert!(
        html.contains("<i class=\"dot offline\"></i><span class=\"t\">Hors ligne · cache local<")
    );

    let mut tls = connected();
    tls.tls_verification_disabled = true;
    let html = render_named(
        Source::fixture(fixture_with(tls)),
        UiState::default(),
        "live-connected-tls",
    );
    // The foot: connected, then the identity; the context is the switcher's.
    assert!(html.contains("<span class=\"state\">Connecté</span>"));
    assert!(html.contains("<span class=\"name\">kind-kwok-bench</span>"));
    assert!(
        html.contains("<span class=\"identity mono\">kind-admin</span>"),
        "the confirmed identity"
    );
    // The main bar: the TLS badge, live, the protected mark.
    assert!(html.contains("class=\"tls-badge\""));
    assert!(html.contains("<i class=\"dot\"></i><span class=\"t\">live · "));
    assert!(html.contains(">Protégé<"));
    assert!(!html.contains(">Annuler<"));
}

/// The fixtures render as the live host does, on a healthy session by default
/// ([`fixture::healthy_connection`]): connected as `kind-admin`, "live · HH:MM" in the
/// main bar, and no banner, dialog, access line or TLS badge unless a test sets one.
#[test]
fn the_fixture_pages_are_connected_with_no_banner_and_no_dialog() {
    for (name, source, ui) in [
        (
            "screen 2",
            Source::fixture(fixture::screen_two()),
            UiState::default(),
        ),
        (
            "ESO view",
            Source::fixture(fixture::eso_view()),
            fixture::eso_ui(),
        ),
    ] {
        let html = render(source, ui);
        for expected in [
            "<span class=\"state\">Connecté</span>",
            "<span class=\"identity mono\">kind-admin</span>",
            "<i class=\"dot\"></i><span class=\"t\">live · ",
            "<span class=\"name\">kind-kwok-bench</span>",
        ] {
            assert!(
                html.contains(expected),
                "{name}: {expected} missing\n{html}"
            );
        }
        for absent in [
            "<section class=\"banner",
            "class=\"dialog",
            "access-line",
            "tls-badge",
            "inert",
        ] {
            assert!(!html.contains(absent), "{name}: {absent} shown\n{html}");
        }
    }
}

#[test]
fn answers_and_switches_are_sent_to_the_host() {
    let fixture = fixture_with(connected());
    let source = Source::fixture(fixture);
    source.answer(ConnectionCommand::Retry).unwrap();
    source.switch_context("prod-eu-west").unwrap();
    let Source::Fixture(fixture) = &source else {
        panic!("a fixture source");
    };
    assert!(matches!(
        fixture.sent_commands().last(),
        Some((
            _,
            Command::Connection {
                request: ConnectionCommand::Retry
            }
        ))
    ));
    assert_eq!(
        fixture.switched_contexts(),
        vec!["prod-eu-west".to_string()]
    );
}

#[test]
fn the_offline_window_reports_the_last_panic_and_no_name() {
    let live = Live::new("exit 0");
    let config = live.config();
    // An installation key and the panic report of the crash that led here.
    std::fs::create_dir_all(&config.dirs.data).unwrap();
    std::fs::write(config.dirs.install_key_file(), [5u8; 32]).unwrap();
    kd_shell::panic::write_panic_report(
        &config.dirs.logs,
        1_800_000_000_000,
        &format!(
            "Kubetaro 0.0.1 panic report\nlocation: {}/crates/core/src/engine/mod.rs:120:9\nmessage: kind-s1\n",
            live.dir.path().display()
        ),
    )
    .unwrap();
    let notice = (Code::GenericEngineOffline, params(&[(param::COUNT, "3")]));
    let source = Source::offline(&config, notice, 1_800_000_000_000);
    let env = kd_shell::ReportEnv {
        ui: kd_ui_dioxus::diagnostic::UI_STACK.to_string(),
        restarts: 3,
        ..kd_shell::ReportEnv::default()
    };
    let report = source.diagnostic_report(&env);
    for expected in [
        "host: live, offline\n",
        "pseudonyms: stable for this installation\n",
        "context: ctx-",
        "restarts after a crash: 3\n",
        "panic-20270115T080000Z.txt at crates/core/src/engine/mod.rs:120:9\n",
    ] {
        assert!(
            report.contains(expected),
            "{expected:?} missing from\n{report}"
        );
    }
    let root = live.dir.path().display().to_string();
    for name in ["kind-s1", "k8s.test", PLUGIN, root.as_str()] {
        assert!(!report.contains(name), "{name} in\n{report}");
    }
    assert!(!live.plugin_ran(), "offline: no plugin runs");
}

/// The paths under `root` with the size of each file, sorted.
fn tree(root: &Path) -> Vec<(PathBuf, u64)> {
    let mut found = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            let meta = std::fs::symlink_metadata(&path).unwrap();
            if meta.is_dir() {
                folders.push(path.clone());
            }
            let size = if meta.is_dir() { 0 } else { meta.len() };
            found.push((path.strip_prefix(root).unwrap().to_path_buf(), size));
        }
    }
    found.sort();
    found
}

/// The window a live start opens offline after crashes ([`Source::offline`], a
/// production path) is the only fixture that holds a real configuration. A switch, an
/// approval, "Open a kubeconfig file…" and "Forget" on it start nothing (on a real
/// host, approving the plugin of `kind-s1` would run it) and write nothing: no
/// preferences, settings or approvals file.
#[test]
fn the_offline_window_runs_no_plugin_and_writes_nothing() {
    let live = Live::new("exit 0");
    let config = live.config();
    let notice = (Code::GenericEngineOffline, params(&[(param::COUNT, "3")]));
    let source = Source::offline(&config, notice, 1_800_000_000_000);
    let current = |source: &Source| {
        source
            .frame()
            .current_context()
            .map(|context| context.name.clone())
    };
    let current_before = current(&source);
    assert_eq!(current_before.as_deref(), Some("kind-s1"));
    let extra = live.dir.path().join("extra.yaml");
    std::fs::write(&extra, EXTRA_KUBECONFIG).unwrap();
    let before = tree(live.dir.path());

    source.switch_context("token-context").unwrap();
    let approve = ConnectionCommand::ApprovePlugin {
        fingerprint: "ab".repeat(32),
    };
    source.answer(approve.clone()).unwrap();
    assert!(source.add_kubeconfig_file(&extra).is_ok());
    source.forget_kubeconfig_file(&kubeconfig());
    std::thread::sleep(Duration::from_millis(200));

    assert!(!live.plugin_ran(), "offline: no plugin runs");
    assert_eq!(tree(live.dir.path()), before, "nothing written");
    for file in [
        config.dirs.preferences_file(),
        config.dirs.settings_file(),
        config.dirs.approvals_file(),
    ] {
        assert!(!file.exists(), "{} written", file.display());
    }
    let frame = source.frame();
    assert_eq!(frame.contexts.len(), 4);
    assert!(
        frame
            .contexts
            .iter()
            .all(|context| context.name != "extra-dev")
    );
    assert_eq!(current(&source), current_before);
    assert_eq!(frame.status.phase, kd_shell::HostPhase::Stopped);
    let Source::Fixture(fixture) = &source else {
        panic!("the offline window is fixed data");
    };
    let sent: Vec<Command> = fixture
        .sent_commands()
        .into_iter()
        .map(|(_, command)| command)
        .collect();
    assert_eq!(sent, vec![Command::Connection { request: approve }]);
    assert_eq!(
        fixture.switched_contexts(),
        vec!["token-context".to_string()]
    );
    assert!(source.notifier().is_none());
    assert!(source.drain_events().is_empty());
    assert!(source.added_kubeconfigs().is_empty());
}

#[test]
fn the_context_picker_comes_before_the_diagnostic_preview() {
    let preview = || {
        Some(kd_ui_dioxus::state::DiagnosticUi {
            text: "Kubetaro diagnostic report\n".to_string(),
            copied: false,
        })
    };
    // Open over the preview, the picker shows alone and dismisses the preview.
    let mut ui = UiState {
        diagnostic: preview(),
        ..UiState::default()
    };
    let _focus = open_picker(&mut ui, None);
    assert!(ui.diagnostic.is_none());
    // A preview left open under an open picker is not drawn and keeps no key.
    let ui = UiState {
        diagnostic: preview(),
        ..ui
    };
    let html = render_named(
        Source::fixture(fixture_with(connected())),
        ui,
        "live-picker-over-diagnostic",
    );
    assert!(!html.contains("id=\"diagnostic-report\""), "{html}");
    let html = render_named(
        Source::fixture(fixture_with(connected())),
        UiState {
            diagnostic: preview(),
            ..UiState::default()
        },
        "live-diagnostic",
    );
    assert!(html.contains("id=\"diagnostic-report\""), "{html}");
}
