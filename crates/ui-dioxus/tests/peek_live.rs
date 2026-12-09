//! Moving the selection of a list (j/k, which opens and moves the peek) on a real
//! `LiveHost` over the in-process fake cluster of the kd-shell testkit: the selection
//! sends what it sent before the peek existed (`Select`, and the chain of the selected
//! ExternalSecret on the External Secrets list, as its docked panel did), plus the
//! detail of a row of the Pods or External Secrets list (built by the core from its
//! state) and the index of what the host holds (memory only). It never sends a request
//! to the cluster, never starts a watch or a LIST that `Select` alone did not, never
//! asks for the chain of a Pod, and never lists the Secrets of the cluster (S1/ENG-24).
//! The only Secret reads a walk may start are those `Select` of a Pod always started:
//! the metadata of the Secrets (and ConfigMaps) of the namespace of the selected Pod,
//! one namespace at a time, never cluster-wide.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use kd_api::resources::ResourceId;
use kd_api::view::TableId;
use kd_api::{Command, Kind, ObjectKey};
use kd_shell::testkit::{InProcessLive, RecordedCall, Scenario, start_live_in_process};
use kd_ui_dioxus::keys::{Effect, KeyContext, KeyInput, KeyName, NavTable, handle_key};
use kd_ui_dioxus::state::{Screen, UiState};

/// The reads the host makes on its own while it runs (the overview probe lists a few
/// kinds, one every few seconds): never a watch, never a Secret.
const PROBED: [&str; 12] = [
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

fn is_probe(call: &RecordedCall) -> bool {
    !call.watch
        && call.method == "GET"
        && PROBED
            .iter()
            .any(|plural| call.path.ends_with(&format!("/{plural}")))
}

/// Waits until the fake cluster received no new request for 500 ms; returns them all.
fn settle(live: &InProcessLive) -> Vec<RecordedCall> {
    let deadline = Instant::now() + Duration::from_secs(15);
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

/// Presses `input` on the list `table` as the window does, then sends what it asks for
/// with the generation of the view shown, and what the peek asks for after it (the
/// detail of its object, the index wanted while it is open). Returns the commands.
fn press(live: &InProcessLive, ui: &mut UiState, table: TableId, input: KeyInput) -> Vec<Command> {
    let pods = live.host.pods().load();
    let external_secrets = live.host.external_secrets().load();
    let kinds = live.host.kind_view().load();
    let (nav, published, generation): (&dyn NavTable, Option<&ObjectKey>, _) = match table {
        TableId::Pods => (
            pods.as_ref(),
            pods.selected.as_ref(),
            kd_shell::generation_of(&pods),
        ),
        TableId::ExternalSecrets => (
            external_secrets.as_ref(),
            external_secrets.selected.as_ref(),
            kd_shell::generation_of(&external_secrets),
        ),
        TableId::Resources => (
            &kinds.table,
            kinds.table.selected.as_ref(),
            kd_shell::generation_of(&kinds.table),
        ),
    };
    let outcome = handle_key(
        ui,
        &input,
        &KeyContext {
            table: nav,
            picker: &[],
            picker_files: &[],
            chain_focus: &[],
            chain_objects: &[],
            chain_shown: false,
            logs: Default::default(),
            known_chain: false,
            exec_block: None,
            dialog_open: false,
            current_context: None,
            palette: &[],
            kind_views: &[],
            issues: None,
        },
    );
    let mut commands: Vec<Command> = outcome
        .effects
        .into_iter()
        .filter_map(|effect| match effect {
            Effect::Send { command, .. } => Some(command),
            _ => None,
        })
        .collect();
    // As `ui::after_peek` does after every key.
    let object = kd_ui_dioxus::peek::object(ui, table, published);
    commands.extend(kd_ui_dioxus::peek::detail_due(ui, table, object.as_ref()));
    live.host.palette().set_wanted(ui.peek_visible());
    for command in &commands {
        live.host
            .send(generation, command.clone())
            .expect("the host takes the command");
    }
    commands
}

/// A click on the first row of the Pods list, as the window does (`select_row`), then
/// what the peek asks for after it. Returns the commands sent.
fn click_first(live: &InProcessLive, ui: &mut UiState) -> Vec<Command> {
    let pods = live.host.pods().load();
    let generation = kd_shell::generation_of(&pods);
    let key = pods.rows[0].key.clone();
    let mut commands: Vec<Command> = kd_ui_dioxus::keys::select_row(ui, pods.as_ref(), 0, key)
        .into_iter()
        .filter_map(|effect| match effect {
            Effect::Send { command, .. } => Some(command),
            _ => None,
        })
        .collect();
    let object = kd_ui_dioxus::peek::object(ui, TableId::Pods, pods.selected.as_ref());
    commands.extend(kd_ui_dioxus::peek::detail_due(
        ui,
        TableId::Pods,
        object.as_ref(),
    ));
    live.host.palette().set_wanted(ui.peek_visible());
    for command in &commands {
        live.host
            .send(generation, command.clone())
            .expect("the host takes the command");
    }
    commands
}

/// Whether a command may come from a move of the selection: the selection itself, the
/// detail of a Pod the peek shows (built by the core, no request), or its end.
fn allowed(command: &Command) -> bool {
    match command {
        Command::Select { .. } | Command::CloseDetail => true,
        Command::OpenDetail { key } => key.kind == Kind::Pod,
        _ => false,
    }
}

/// The namespace of the Secrets (or ConfigMaps) a request reads, if any.
fn config_namespace(call: &RecordedCall) -> Option<String> {
    let rest = call.path.strip_prefix("/api/v1/namespaces/")?;
    let (namespace, plural) = rest.split_once('/')?;
    matches!(plural, "secrets" | "configmaps").then(|| namespace.to_string())
}

#[test]
fn walking_the_selection_with_the_peek_sends_no_request_and_no_watch() {
    let live = start_live_in_process(Scenario::Healthy).expect("the live host starts");
    assert!(live.wait_until_settled(Duration::from_secs(30)));
    let before = settle(&live);

    // 1. Within the namespace of the S1 story (the Secrets of a namespace with
    //    ExternalSecrets are already watched): 40 rows down, 10 up, then Escape.
    let pods = live.host.pods();
    let namespace = kd_shell::stories::S1_NAMESPACE.to_string();
    live.host
        .send(
            kd_shell::generation_of(&pods.load()),
            Command::SetNamespace {
                table: TableId::Pods,
                namespace: Some(namespace.clone()),
            },
        )
        .expect("the namespace token");
    assert!(
        live.host.wait_for(Duration::from_secs(5), |_| {
            pods.load().namespace.as_deref() == Some(namespace.as_str())
        }),
        "the core shows the namespace"
    );
    let mut ui = UiState::default();
    let mut sent = Vec::new();
    for _ in 0..40 {
        sent.extend(press(&live, &mut ui, TableId::Pods, KeyInput::char("j")));
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(ui.peek_visible(), "the selection opened the peek");
    for _ in 0..10 {
        sent.extend(press(&live, &mut ui, TableId::Pods, KeyInput::char("k")));
    }
    sent.extend(press(
        &live,
        &mut ui,
        TableId::Pods,
        KeyInput::plain(KeyName::Escape),
    ));
    assert!(!ui.peek_visible());
    // Longer than the interval of the namespaces of interest (500 ms).
    std::thread::sleep(Duration::from_millis(1_200));
    let after = settle(&live);
    for command in &sent {
        assert!(allowed(command), "the walk sent {command:?}");
    }
    assert!(
        sent.iter()
            .any(|command| matches!(command, Command::OpenDetail { .. })),
        "the peek asked the core for the detail of its Pod"
    );
    let known: BTreeSet<&RecordedCall> = before.iter().collect();
    for call in &after[before.len()..] {
        assert!(
            known.contains(call) || is_probe(call),
            "the walk asked {call:?}"
        );
        assert!(!call.watch, "a watch started: {call:?}");
        assert!(!call.path.contains("secrets"), "a Secret read: {call:?}");
    }

    // 2. A Pod in a namespace with no ExternalSecret, whose Secrets nothing watches
    //    yet: its selection adds the metadata of the Secrets and ConfigMaps of that one
    //    namespace (as `Select` always did, so that its chain is ready), and the next
    //    selection elsewhere takes it away. Never another namespace, never the cluster.
    let bare = kd_shell::testkit::BARE_NAMESPACE;
    let status = live.host.status();
    assert_eq!(
        status.freshness(Kind::Secret, Some(bare)),
        None,
        "nothing watches the Secrets of {bare} before the walk"
    );
    set_pods_namespace(&live, Some(bare));
    let before = settle(&live);
    // The core already moved its selection to the only row the namespace shows (a
    // namespace change replaces a hidden selection): the user clicks it.
    let mut ui = UiState::default();
    let sent = click_first(&live, &mut ui);
    assert_eq!(
        ui.peek.key.as_ref().map(|key| key.name.as_str()),
        Some(kd_shell::testkit::BARE_POD)
    );
    for command in &sent {
        assert!(allowed(command), "the selection sent {command:?}");
    }
    assert!(
        live.host.wait_for(Duration::from_secs(5), |status| {
            status.freshness(Kind::Secret, Some(bare)) == Some(&kd_api::Freshness::Live)
        }),
        "the selected Pod makes the Secrets of its namespace interesting"
    );
    std::thread::sleep(Duration::from_millis(1_200));
    let after = settle(&live);
    let known: BTreeSet<&RecordedCall> = before.iter().collect();
    let mut bare_reads = 0;
    for call in &after[before.len()..] {
        if known.contains(call) || is_probe(call) {
            continue;
        }
        assert_eq!(
            config_namespace(call).as_deref(),
            Some(bare),
            "the selection asked {call:?}"
        );
        bare_reads += 1;
    }
    assert!(
        bare_reads > 0,
        "the reads of {bare} are visible to the test"
    );
    // The selection moves to a Pod of the S1 namespace: the Secrets of the bare
    // namespace leave the interest, with their watch.
    set_pods_namespace(&live, Some(kd_shell::stories::S1_NAMESPACE));
    let mut ui = UiState::default();
    for command in click_first(&live, &mut ui) {
        assert!(allowed(&command), "the selection sent {command:?}");
    }
    assert!(
        live.host.wait_for(Duration::from_secs(5), |status| {
            status.freshness(Kind::Secret, Some(bare)).is_none()
        }),
        "one namespace at a time: the Secrets of {bare} are no longer watched"
    );
    let after = settle(&live);
    assert!(
        after.iter().all(|call| call.path != "/api/v1/secrets"),
        "never a cluster-wide Secret list (S1/ENG-24)"
    );
    // 3. Across namespaces (every namespace, the most severe first): the selection
    //    still only selects. The Secrets of the namespace of the selected Pod are those
    //    `Select` makes interesting, as before the peek; never a chain request, never
    //    another kind, never the Secrets of the cluster.
    live.host
        .send(
            kd_shell::generation_of(&pods.load()),
            Command::SetNamespace {
                table: TableId::Pods,
                namespace: None,
            },
        )
        .expect("every namespace");
    assert!(
        live.host
            .wait_for(Duration::from_secs(5), |_| pods.load().namespace.is_none())
    );
    let before = settle(&live);
    let mut ui = UiState::default();
    let mut sent = Vec::new();
    let mut visited = BTreeSet::new();
    for _ in 0..60 {
        sent.extend(press(&live, &mut ui, TableId::Pods, KeyInput::char("j")));
        if let Some(key) = &ui.peek.key {
            visited.extend(key.namespace.clone());
        }
    }
    std::thread::sleep(Duration::from_millis(1_200));
    let after = settle(&live);
    for command in &sent {
        assert!(allowed(command), "the walk sent {command:?}");
    }
    assert!(
        visited.len() > 1,
        "the walk crossed namespaces: {visited:?}"
    );
    let known: BTreeSet<&RecordedCall> = before.iter().collect();
    for call in &after[before.len()..] {
        let selected_namespace = config_namespace(call).is_some_and(|ns| visited.contains(&ns));
        assert!(
            known.contains(call) || is_probe(call) || selected_namespace,
            "the walk asked {call:?}"
        );
    }
    assert!(
        after.iter().all(|call| call.path != "/api/v1/secrets"),
        "never a cluster-wide Secret list (S1/ENG-24)"
    );

    assert!(live.cluster.unmatched_requests().is_empty());
    live.shutdown().expect("the live host stops");
}

/// Shows the Pods of `namespace` (the namespace token) and waits for the core.
fn set_pods_namespace(live: &InProcessLive, namespace: Option<&str>) {
    let pods = live.host.pods();
    live.host
        .send(
            kd_shell::generation_of(&pods.load()),
            Command::SetNamespace {
                table: TableId::Pods,
                namespace: namespace.map(str::to_string),
            },
        )
        .expect("the namespace token");
    assert!(
        live.host.wait_for(Duration::from_secs(5), |_| {
            pods.load().namespace.as_deref() == namespace
        }),
        "the core shows the namespace {namespace:?}"
    );
}

/// Whether `call` reads one ExternalSecret (its detail), not a list.
fn is_external_secret_get(call: &RecordedCall) -> bool {
    call.path.contains("/externalsecrets/")
}

/// The External Secrets list: the selection asks for the chain of its ExternalSecret,
/// as the docked panel did, and the peek for its detail (built by the core from its
/// state). Nothing reaches the cluster: the namespaces of ExternalSecrets are already
/// the namespaces of interest.
#[test]
fn walking_the_external_secrets_list_asks_the_core_only() {
    let live = start_live_in_process(Scenario::Healthy).expect("the live host starts");
    assert!(live.wait_until_settled(Duration::from_secs(30)));
    let external_secrets = live.host.external_secrets();
    assert!(live.host.wait_for(
        Duration::from_secs(10),
        |_| external_secrets.load().row_count() > 30
    ));
    let before = settle(&live);
    let mut ui = UiState {
        screen: Screen::ExternalSecrets,
        ..UiState::default()
    };
    let mut sent = Vec::new();
    for _ in 0..30 {
        sent.extend(press(
            &live,
            &mut ui,
            TableId::ExternalSecrets,
            KeyInput::char("j"),
        ));
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(ui.peek_visible(), "the selection opened the peek");
    std::thread::sleep(Duration::from_millis(1_200));
    let after = settle(&live);
    for command in &sent {
        let fine = match command {
            Command::Select { .. } | Command::CloseDetail => true,
            Command::RequestChain { start } | Command::OpenDetail { key: start } => {
                start.kind == Kind::ExternalSecret
            }
            _ => false,
        };
        assert!(fine, "the walk sent {command:?}");
    }
    let known: BTreeSet<&RecordedCall> = before.iter().collect();
    for call in &after[before.len()..] {
        assert!(
            known.contains(call) || is_probe(call),
            "the walk asked {call:?}"
        );
        assert!(!is_external_secret_get(call), "a detail GET: {call:?}");
    }
    assert!(after.iter().all(|call| call.path != "/api/v1/secrets"));
    assert!(live.cluster.unmatched_requests().is_empty());
    live.shutdown().expect("the live host stops");
}

/// The generic table of ExternalSecrets (custom resources) in a namespace the engine
/// does not watch (the limited user of `RbacLimited` has the ESO of `payments` and
/// `web` only): a selection only selects. The detail of such a row is a request to
/// the cluster (the generic browser fetches it), so the peek shows its cells and asks
/// for nothing; only Enter (the full detail) fetches it.
#[test]
fn walking_a_generic_table_of_external_secrets_sends_no_request() {
    let live = start_live_in_process(Scenario::RbacLimited).expect("the live host starts");
    assert!(live.wait_until_settled(Duration::from_secs(30)));
    let externalsecrets = ResourceId::of("external-secrets.io", "externalsecrets");
    let kinds = live.host.kind_view();
    live.host
        .send(
            kd_shell::generation_of(&kinds.load().table),
            Command::OpenKind {
                kind: externalsecrets,
            },
        )
        .expect("the kind opens");
    assert!(live.host.wait_for(Duration::from_secs(10), |_| {
        kinds.load().kind == Some(externalsecrets)
    }));
    let namespace = "batch";
    live.host
        .send(
            kd_shell::generation_of(&kinds.load().table),
            Command::SetKindNamespace {
                namespace: Some(namespace.to_string()),
            },
        )
        .expect("the namespace token");
    assert!(
        live.host.wait_for(Duration::from_secs(10), |_| {
            let view = kinds.load();
            view.namespace.as_deref() == Some(namespace) && view.table.row_count() > 3
        }),
        "the generic table lists the ExternalSecrets of {namespace}: {:?} {:?} {:?}",
        live.cluster.unmatched_requests(),
        live.cluster
            .requests()
            .iter()
            .filter(|c| c.path.contains("externalsecrets"))
            .collect::<Vec<_>>(),
        kinds.load().status
    );
    let first = kinds.load().table.rows[0].key.clone();
    assert_eq!(first.kind, Kind::ExternalSecret);
    assert!(
        !live
            .host
            .external_secrets()
            .load()
            .rows
            .iter()
            .any(|row| row.key.namespace.as_deref() == Some(namespace)),
        "the engine does not hold the ExternalSecrets of {namespace}"
    );
    let before = settle(&live);
    let mut ui = UiState {
        screen: Screen::Kind(externalsecrets),
        ..UiState::default()
    };
    let mut sent = Vec::new();
    for _ in 0..6 {
        sent.extend(press(
            &live,
            &mut ui,
            TableId::Resources,
            KeyInput::char("j"),
        ));
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(ui.peek_visible(), "the selection opened the peek");
    std::thread::sleep(Duration::from_millis(1_200));
    let after = settle(&live);
    for command in &sent {
        assert!(
            matches!(command, Command::Select { .. }),
            "the walk sent {command:?}"
        );
    }
    let known: BTreeSet<&RecordedCall> = before.iter().collect();
    for call in &after[before.len()..] {
        assert!(!is_external_secret_get(call), "a detail GET: {call:?}");
        assert!(
            known.contains(call) || is_probe(call),
            "the walk asked {call:?}"
        );
    }
    assert!(after.iter().all(|call| call.path != "/api/v1/secrets"));
    live.shutdown().expect("the live host stops");
}
