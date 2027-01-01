//! The detail view and its logs over a real `LiveHost` (the live path) and the
//! in-process fake cluster of the kd-shell testkit: no socket, no kubeconfig of the
//! machine. The events of the live host fold into `HostData` and render like the
//! fixtures.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use dioxus::prelude::*;
use kd_api::detail::{DetailSummary, DetailTab};
use kd_api::view::TableId;
use kd_api::{Command, Event, Kind, ObjectKey};
use kd_catalog::Catalog;
use kd_shell::testkit::{
    BARE_NAMESPACE, BARE_POD, InProcessLive, RecordedCall, Scenario, start_live_in_process,
};
use kd_ui_dioxus::keys::{
    Effect, KeyContext, KeyInput, KeyName, close_detail, handle_key, open_detail, select_tab,
};
use kd_ui_dioxus::logs::LogsNav;
use kd_ui_dioxus::source::{Fixture, HostData, Source};
use kd_ui_dioxus::state::UiState;
use kd_ui_dioxus::ui::{App, AppContext};

#[test]
fn the_live_host_feeds_the_detail_and_its_logs() {
    let live = start_live_in_process(Scenario::Healthy).expect("the live host starts");
    assert!(live.wait_until_settled(Duration::from_secs(30)));
    let pod = kd_shell::stories::s1_pod();
    let pods = live.host.pods().load();
    let generation = kd_shell::generation_of(&pods);
    // `l` on the Pod: OpenDetail now, StartLogs once the detail is there.
    let mut ui = UiState::default();
    let effects = open_detail(&mut ui, TableId::Pods, pod.clone(), DetailTab::Logs);
    for effect in effects {
        if let Effect::Send { command, .. } = effect {
            assert_eq!(command, Command::OpenDetail { key: pod.clone() });
            live.host.send(generation, command).expect("OpenDetail");
        }
    }

    let mut data = HostData::default();
    let events = live.host.events();
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut started = false;
    let mut log_state_seen = false;
    while Instant::now() < deadline && !(started && log_state_seen) {
        let Some(message) = events.recv_timeout(Duration::from_millis(50)) else {
            continue;
        };
        if matches!(message.body, Event::LogState { .. }) {
            log_state_seen = true;
        }
        let context_gen = live.host.pods().load().context_gen;
        data.apply(message, context_gen);
        // As the wake loop does: the StartLogs goes once the detail is there.
        if !started
            && let Some(command) =
                kd_ui_dioxus::logs::start_pending_logs(&mut ui, data.detail.as_deref())
        {
            data.logs.write().expect_new_session();
            live.host.send(generation, command).expect("StartLogs");
            started = true;
        }
    }
    let detail = data
        .detail
        .clone()
        .expect("DetailUpdated from the live host");
    assert_eq!(detail.key, pod);
    assert!(matches!(detail.summary, DetailSummary::Pod(_)));
    assert!(started, "StartLogs was sent on the default container");
    assert!(log_state_seen, "the live host answered the log session");

    let mut fixture = Fixture::new(
        (*live.host.pods().load()).clone(),
        (*live.host.external_secrets().load()).clone(),
        live.host.status(),
        live.host.now(),
    );
    fixture.data = data;
    live.shutdown().expect("the live host stops");

    let context = AppContext {
        source: Source::fixture(fixture),
        catalog: Catalog::french_utc(),
        preferences: None,
        initial: ui,
        downloads: None,
    };
    let mut dom = VirtualDom::new(App).with_root_context(context);
    dom.rebuild_in_place();
    let html = dioxus_ssr::render(&dom);
    // The detail of the Pod: its name, its namespace among its facts.
    assert!(html.contains(&format!(
        "id=\"detail-name\" title=\"{0}\">{0}</h2>",
        pod.name
    )));
    assert!(html.contains(">payments</button>"));
    assert!(html.contains("class=\"log-state"));
    assert!(html.contains(">Logs</button>"));
}

// ---------------------------------------------------------------- no new request

/// Waits until the fake cluster has had no new request for half a second, then returns
/// every request it had.
fn settle(live: &InProcessLive) -> Vec<RecordedCall> {
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut count = live.cluster.requests().len();
    let mut quiet_since = Instant::now();
    while quiet_since.elapsed() < Duration::from_millis(500) {
        assert!(Instant::now() < deadline, "the requests never settle");
        std::thread::sleep(Duration::from_millis(20));
        let now = live.cluster.requests().len();
        if now != count {
            count = now;
            quiet_since = Instant::now();
        }
    }
    live.cluster.requests()
}

/// The LISTs the host sends on its own timer for the counts of the dashboard and the
/// sidebar (one per kind of the generic browser, never a watch): not caused by a move
/// of the detail.
fn is_count_probe(call: &RecordedCall) -> bool {
    const COUNTED: [&str; 12] = [
        "nodes",
        "deployments",
        "persistentvolumeclaims",
        "services",
        "endpoints",
        "ingresses",
        "configmaps",
        "serviceaccounts",
        "roles",
        "rolebindings",
        "clusterroles",
        "clusterrolebindings",
    ];
    !call.watch
        && call.method == "GET"
        && COUNTED
            .iter()
            .any(|plural| call.path.ends_with(&format!("/{plural}")))
}

/// What the moves of the detail send, and what reaches the cluster after each.
struct Recorder<'a> {
    live: &'a InProcessLive,
    seen: BTreeSet<RecordedCall>,
}

impl Recorder<'_> {
    /// Sends the commands of `effects` as the window does (the index of what the host
    /// holds stays wanted while the detail is open, for its related column), waits for
    /// the cluster to settle, and returns the commands sent and the new requests.
    fn step(&mut self, ui: &UiState, effects: Vec<Effect>) -> (Vec<Command>, Vec<RecordedCall>) {
        let generation = kd_shell::generation_of(&self.live.host.pods().load());
        let mut sent = Vec::new();
        for effect in effects {
            if let Effect::Send { command, .. } = effect {
                sent.push(command.clone());
                self.live.host.send(generation, command).expect("sent");
            }
        }
        let wanted = ui.palette.open || ui.detail.is_some();
        self.live.host.palette().set_wanted(wanted);
        let mut new = Vec::new();
        for call in settle(self.live) {
            if !is_count_probe(&call) && self.seen.insert(call.clone()) {
                new.push(call);
            }
        }
        (sent, new)
    }
}

/// Notes whether the object of the open detail `key` fails, as the window notes it
/// before each key (`ui::detail::note_failing`): here from the tabs of the detail the
/// core sends (Why only while it fails). Returns it.
fn note_failing(ui: &mut UiState, live: &InProcessLive, key: &ObjectKey) -> bool {
    let events = live.host.events();
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        let Some(message) = events.recv_timeout(Duration::from_millis(50)) else {
            continue;
        };
        if let Event::DetailUpdated { detail } = message.body
            && detail.key == *key
        {
            let failing = detail.tabs.contains(&DetailTab::Why);
            if let Some(open) = ui.detail.as_mut() {
                open.failing = failing;
            }
            return failing;
        }
    }
    panic!("no DetailUpdated for {}", key.name);
}

/// A key press on the detail, as the window gives it to the reducer.
fn press(ui: &mut UiState, live: &InProcessLive, key: KeyName) -> Vec<Effect> {
    let pods = live.host.pods().load();
    let name = format!("{key:?}");
    let outcome = handle_key(
        ui,
        &KeyInput::plain(key),
        &KeyContext {
            table: pods.as_ref(),
            picker: &[],
            picker_files: &[],
            chain_focus: &[],
            chain_objects: &[],
            chain_shown: false,
            chain_steps: &[],
            logs: LogsNav::default(),
            known_chain: false,
            exec_block: None,
            edit_block: None,
            dialog_open: false,
            current_context: None,
            palette: &[],
            kind_views: &[],
            issues: None,
            namespace_token: false,
            kinds: &kd_api::resources::KindList::default(),
        },
    );
    assert!(outcome.handled, "{name}");
    outcome.effects
}

/// Whether opening a detail sent one LIST at most, of the Events of its object.
fn only_events(new: &[RecordedCall]) -> bool {
    new.len() <= 1 && (new.iter()).all(|call| !call.watch && call.path.ends_with("/events"))
}

/// Opening a detail reads the Events of its object. Beside that, it and the moves between its
/// tabs send no request, no watch and no LIST: YAML GETs the object once, the arrows pass over the Why tab of
/// an object that fails without asking for the chain (a chain request widens the
/// Secret/ConfigMap watches; an object that runs has no Why tab), and opening a related
/// object from the detail sends what opening it from its list sends (its `OpenDetail`,
/// built from the state of the core).
#[test]
fn detail_moves_send_nothing_new_to_the_cluster() {
    let live = start_live_in_process(Scenario::Healthy).expect("the live host starts");
    assert!(live.wait_until_settled(Duration::from_secs(30)));
    let mut recorder = Recorder {
        live: &live,
        seen: settle(&live).into_iter().collect(),
    };
    let bare = ObjectKey::namespaced(Kind::Pod, BARE_NAMESPACE, BARE_POD);
    let secret = ObjectKey::namespaced(
        Kind::Secret,
        kd_shell::stories::S1_NAMESPACE,
        kd_shell::stories::S1_SECRET,
    );
    for (key, table) in [
        (kd_shell::stories::s1_pod(), TableId::Pods),
        (bare, TableId::Pods),
        (
            kd_shell::stories::s1_external_secret(),
            TableId::ExternalSecrets,
        ),
    ] {
        let mut ui = UiState::default();
        let effects = open_detail(&mut ui, table, key.clone(), DetailTab::Overview);
        let (sent, new) = recorder.step(&ui, effects);
        assert_eq!(sent, vec![Command::OpenDetail { key: key.clone() }]);
        assert!(
            only_events(&new),
            "{}: opening the detail: {new:?}",
            key.name
        );
        // The S1 Pod and ExternalSecret fail: their Why tab shows. The Pod of the bare
        // namespace runs: it has none.
        let failing = note_failing(&mut ui, &live, &key);
        assert_eq!(failing, key.name != BARE_POD, "{}: its Why tab", key.name);

        let effects = select_tab(&mut ui, table, DetailTab::Events);
        let (sent, new) = recorder.step(&ui, effects);
        assert_eq!(
            (sent, new),
            (Vec::new(), Vec::new()),
            "{}: Events",
            key.name
        );

        let effects = select_tab(&mut ui, table, DetailTab::Yaml);
        let (sent, new) = recorder.step(&ui, effects);
        assert_eq!(sent, vec![Command::RequestYaml { key: key.clone() }]);
        assert_eq!(
            new.len(),
            1,
            "{}: YAML GETs the object once: {new:?}",
            key.name
        );
        assert!(!new[0].watch && new[0].method == "GET");
        assert!(new[0].path.ends_with(&format!("/{}", key.name)), "{new:?}");

        let effects = select_tab(&mut ui, table, DetailTab::Overview);
        let (sent, new) = recorder.step(&ui, effects);
        assert_eq!(
            (sent, new),
            (Vec::new(), Vec::new()),
            "{}: Overview",
            key.name
        );

        // → from Overview lands on Why (on Events without it) and asks for nothing; ←
        // goes back.
        let effects = press(&mut ui, &live, KeyName::ArrowRight);
        let next = if failing {
            DetailTab::Why
        } else {
            DetailTab::Events
        };
        assert_eq!(ui.detail.as_ref().map(|detail| detail.tab), Some(next));
        let (sent, new) = recorder.step(&ui, effects);
        assert_eq!(
            (sent, new),
            (Vec::new(), Vec::new()),
            "{}: → onto {next:?}",
            key.name
        );
        let effects = press(&mut ui, &live, KeyName::ArrowLeft);
        let (sent, new) = recorder.step(&ui, effects);
        assert_eq!(
            (sent, new),
            (Vec::new(), Vec::new()),
            "{}: ← back",
            key.name
        );

        // A related object (the Secret of the chain), as its link opens it: what its
        // list sends for the same object.
        let effects = open_detail(&mut ui, table, secret.clone(), DetailTab::Overview);
        let (sent, new) = recorder.step(&ui, effects);
        let mut from_list = UiState::default();
        let list_effects = open_detail(&mut from_list, table, secret.clone(), DetailTab::Overview);
        let list_sent: Vec<Command> = list_effects
            .into_iter()
            .filter_map(|effect| match effect {
                Effect::Send { command, .. } => Some(command),
                _ => None,
            })
            .collect();
        assert_eq!(sent, list_sent);
        assert!(
            only_events(&new),
            "{}: the related Secret: {new:?}",
            key.name
        );

        let effects = close_detail(&mut ui);
        let (sent, new) = recorder.step(&ui, effects);
        assert_eq!(sent, vec![Command::CloseDetail]);
        assert_eq!(new, Vec::new(), "{}: closing", key.name);
    }
    live.shutdown().expect("the live host stops");
}
