//! Moving the selection of a list with the detail drawer open (Enter, then j/k: the
//! drawer follows) on a real `LiveHost` over the in-process fake cluster of the kd-shell
//! testkit. On the Pods and External Secrets lists the selection sends `Select` (and the
//! chain of the selected ExternalSecret, as before), the drawer the detail of its row
//! (built by the core from its state) and the index of what the host holds (memory
//! only): never a request to the cluster but the Events of the object where it stops, never
//! a watch or another LIST that `Select` alone did not start, never the chain of a Pod,
//! never the Secrets of the cluster (S1/ENG-24). The only Secret reads a walk may start are those `Select` of a Pod
//! always started: the metadata of the Secrets (and ConfigMaps) of the namespace of the
//! selected Pod, one namespace at a time, never cluster-wide. On a generic list the
//! detail of a row is a cluster read: j/k pressed fast read the row where they stop,
//! once, never one row per key.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use kd_api::resources::ResourceId;
use kd_api::view::{NamespaceFilter, TableId};
use kd_api::{Command, Kind, ObjectKey};
use kd_shell::testkit::{InProcessLive, RecordedCall, Scenario, start_live_in_process};
use kd_ui_dioxus::keys::{Effect, KeyContext, KeyInput, KeyName, NavTable, handle_key};
use kd_ui_dioxus::state::FOLLOW_DEBOUNCE;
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
/// with the generation of the view shown, and what the drawer asks for after it (the
/// detail it waited to read, the index wanted while it is open). Returns the commands.
fn press(live: &InProcessLive, ui: &mut UiState, table: TableId, input: KeyInput) -> Vec<Command> {
    let pods = live.host.pods().load();
    let external_secrets = live.host.external_secrets().load();
    let kinds = live.host.kind_view().load();
    let (nav, generation): (&dyn NavTable, _) = match table {
        TableId::Pods => (pods.as_ref(), kd_shell::generation_of(&pods)),
        TableId::ExternalSecrets => (
            external_secrets.as_ref(),
            kd_shell::generation_of(&external_secrets),
        ),
        TableId::Resources => (&kinds.table, kd_shell::generation_of(&kinds.table)),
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
            chain_steps: &[],
            logs: Default::default(),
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
    let mut commands: Vec<Command> = outcome
        .effects
        .into_iter()
        .filter_map(|effect| match effect {
            Effect::Send { command, .. } => Some(command),
            _ => None,
        })
        .collect();
    // As `ui::after_drawer` does after every key (and its wake timer once the pause is
    // over, [`rest`]).
    commands.extend(kd_ui_dioxus::drawer::take_due(ui).map(|(_, command)| command));
    live.host.palette().set_wanted(ui.detail.is_some());
    for command in &commands {
        live.host
            .send(generation, command.clone())
            .expect("the host takes the command");
    }
    commands
}

/// The selection rests: the wake timer of the window sends the detail the drawer waited
/// to read ([`kd_ui_dioxus::drawer::take_due`]). Returns the commands sent.
fn rest(live: &InProcessLive, ui: &mut UiState) -> Vec<Command> {
    std::thread::sleep(FOLLOW_DEBOUNCE + Duration::from_millis(50));
    let generation = kd_shell::generation_of(&live.host.kind_view().load().table);
    let commands: Vec<Command> = kd_ui_dioxus::drawer::take_due(ui)
        .map(|(_, command)| command)
        .into_iter()
        .collect();
    for command in &commands {
        live.host
            .send(generation, command.clone())
            .expect("the host takes the command");
    }
    commands
}

/// A click on the first row of the Pods list, as the window does (the drawer opens on
/// it, [`kd_ui_dioxus::drawer::click_row`]). Returns the commands sent.
fn click_first(live: &InProcessLive, ui: &mut UiState) -> Vec<Command> {
    let pods = live.host.pods().load();
    let generation = kd_shell::generation_of(&pods);
    let key = pods.rows[0].key.clone();
    let commands: Vec<Command> = kd_ui_dioxus::drawer::click_row(ui, pods.as_ref(), 0, key)
        .into_iter()
        .filter_map(|effect| match effect {
            Effect::Send { command, .. } => Some(command),
            _ => None,
        })
        .collect();
    live.host.palette().set_wanted(ui.detail.is_some());
    for command in &commands {
        live.host
            .send(generation, command.clone())
            .expect("the host takes the command");
    }
    commands
}

/// Whether a command may come from a move of the selection: the selection itself, the
/// detail of a Pod the drawer shows (built by the core, no request), or its end.
fn allowed(command: &Command) -> bool {
    match command {
        Command::Select { .. } | Command::CloseDetail => true,
        Command::OpenDetail { key } => key.kind == Kind::Pod,
        _ => false,
    }
}

/// Whether `call` lists the Events of the object of a detail.
fn is_events_of_object(call: &RecordedCall) -> bool {
    !call.watch && call.path.ends_with("/events") && call.path.contains("/namespaces/")
}

/// How many times the Events of the object of a detail were read.
fn event_reads(calls: &[RecordedCall]) -> usize {
    (calls.iter())
        .filter(|call| is_events_of_object(call))
        .count()
}

/// The namespace of the Secrets (or ConfigMaps) a request reads, if any.
fn config_namespace(call: &RecordedCall) -> Option<String> {
    let rest = call.path.strip_prefix("/api/v1/namespaces/")?;
    let (namespace, plural) = rest.split_once('/')?;
    matches!(plural, "secrets" | "configmaps").then(|| namespace.to_string())
}

#[test]
fn walking_the_pods_with_the_drawer_open_sends_no_request_and_no_watch() {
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
                namespace: NamespaceFilter::one(namespace.clone()),
            },
        )
        .expect("the namespace token");
    assert!(
        live.host.wait_for(Duration::from_secs(5), |_| {
            pods.load().namespace.single() == Some(namespace.as_str())
        }),
        "the core shows the namespace"
    );
    let mut ui = UiState::default();
    let mut sent = press(&live, &mut ui, TableId::Pods, KeyInput::char("j"));
    sent.extend(press(
        &live,
        &mut ui,
        TableId::Pods,
        KeyInput::plain(KeyName::Enter),
    ));
    assert!(ui.detail.is_some(), "Enter opened the drawer");
    for _ in 0..40 {
        sent.extend(press(&live, &mut ui, TableId::Pods, KeyInput::char("j")));
        std::thread::sleep(Duration::from_millis(5));
    }
    for _ in 0..10 {
        sent.extend(press(&live, &mut ui, TableId::Pods, KeyInput::char("k")));
    }
    sent.extend(press(
        &live,
        &mut ui,
        TableId::Pods,
        KeyInput::plain(KeyName::Escape),
    ));
    assert!(ui.detail.is_none(), "Escape closed the drawer");
    // Longer than the interval of the namespaces of interest (500 ms).
    std::thread::sleep(Duration::from_millis(1_200));
    let after = settle(&live);
    for command in &sent {
        assert!(allowed(command), "the walk sent {command:?}");
    }
    assert!(
        sent.iter()
            .any(|command| matches!(command, Command::OpenDetail { .. })),
        "the drawer asked the core for the detail of its Pod"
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
        ui.detail.as_ref().map(|detail| detail.key.name.as_str()),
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
        if known.contains(call) || is_probe(call) || is_events_of_object(call) {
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
    //    `Select` makes interesting, as before the drawer; never a chain request, never
    //    another kind, never the Secrets of the cluster.
    live.host
        .send(
            kd_shell::generation_of(&pods.load()),
            Command::SetNamespace {
                table: TableId::Pods,
                namespace: NamespaceFilter::all(),
            },
        )
        .expect("every namespace");
    assert!(
        live.host
            .wait_for(Duration::from_secs(5), |_| pods.load().namespace.is_all())
    );
    let before = settle(&live);
    let mut ui = UiState::default();
    let mut sent = press(&live, &mut ui, TableId::Pods, KeyInput::char("j"));
    sent.extend(press(
        &live,
        &mut ui,
        TableId::Pods,
        KeyInput::plain(KeyName::Enter),
    ));
    let mut visited = BTreeSet::new();
    for _ in 0..60 {
        sent.extend(press(&live, &mut ui, TableId::Pods, KeyInput::char("j")));
        if let Some(detail) = &ui.detail {
            visited.extend(detail.key.namespace.clone());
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
            known.contains(call)
                || is_probe(call)
                || selected_namespace
                || is_events_of_object(call),
            "the walk asked {call:?}"
        );
    }
    assert_eq!(
        event_reads(&after[before.len()..]),
        1,
        "those of the Pod where it stops"
    );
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
                namespace: NamespaceFilter::from_names(namespace),
            },
        )
        .expect("the namespace token");
    assert!(
        live.host.wait_for(Duration::from_secs(5), |_| {
            pods.load().namespace.single() == namespace
        }),
        "the core shows the namespace {namespace:?}"
    );
}

/// Whether `call` reads one ExternalSecret (its detail), not a list.
fn is_external_secret_get(call: &RecordedCall) -> bool {
    call.path.contains("/externalsecrets/")
}

/// The External Secrets list: the selection asks for the chain of its ExternalSecret,
/// and the drawer for its detail (built by the core from its state). Nothing but the Events of
/// the last one reaches the cluster: the namespaces of ExternalSecrets are already the
/// namespaces of interest.
#[test]
fn walking_the_external_secrets_list_reads_only_the_events_where_it_stops() {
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
    let mut sent = press(
        &live,
        &mut ui,
        TableId::ExternalSecrets,
        KeyInput::char("j"),
    );
    sent.extend(press(
        &live,
        &mut ui,
        TableId::ExternalSecrets,
        KeyInput::plain(KeyName::Enter),
    ));
    assert!(ui.detail.is_some(), "Enter opened the drawer");
    for _ in 0..30 {
        sent.extend(press(
            &live,
            &mut ui,
            TableId::ExternalSecrets,
            KeyInput::char("j"),
        ));
        std::thread::sleep(Duration::from_millis(5));
    }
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
            known.contains(call) || is_probe(call) || is_events_of_object(call),
            "the walk asked {call:?}"
        );
        assert!(!is_external_secret_get(call), "a detail GET: {call:?}");
    }
    assert_eq!(event_reads(&after[before.len()..]), 1);
    assert!(after.iter().all(|call| call.path != "/api/v1/secrets"));
    assert!(live.cluster.unmatched_requests().is_empty());
    live.shutdown().expect("the live host stops");
}

/// The generic table of ExternalSecrets (custom resources) in a namespace the engine
/// does not watch (the limited user of `RbacLimited` has the ESO of `payments` and
/// `web` only): the detail of such a row is a request to the cluster (the generic
/// browser fetches it). Enter reads the first row; j/k pressed fast then read only the
/// row where they stop, once the selection rests: never the rows passed over.
#[test]
fn walking_a_generic_table_with_the_drawer_reads_only_where_it_stops() {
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
                namespace: NamespaceFilter::one(namespace),
            },
        )
        .expect("the namespace token");
    assert!(
        live.host.wait_for(Duration::from_secs(10), |_| {
            let view = kinds.load();
            view.namespace.single() == Some(namespace) && view.table.row_count() > 3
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
    let rows: Vec<ObjectKey> = kinds
        .load()
        .table
        .rows
        .iter()
        .map(|row| row.key.clone())
        .collect();
    let first = rows[0].clone();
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
    let mut sent = press(&live, &mut ui, TableId::Resources, KeyInput::char("j"));
    sent.extend(press(
        &live,
        &mut ui,
        TableId::Resources,
        KeyInput::plain(KeyName::Enter),
    ));
    assert!(ui.detail.is_some(), "Enter opened the drawer");
    // Three rows down, fast (well under the pause of the drawer).
    for _ in 0..3 {
        sent.extend(press(
            &live,
            &mut ui,
            TableId::Resources,
            KeyInput::char("j"),
        ));
        std::thread::sleep(Duration::from_millis(20));
    }
    let last = ui.detail.as_ref().expect("the drawer").key.clone();
    assert_eq!(last, rows[3]);
    sent.extend(rest(&live, &mut ui));
    std::thread::sleep(Duration::from_millis(1_200));
    let after = settle(&live);
    let opened: Vec<&ObjectKey> = sent
        .iter()
        .filter_map(|command| match command {
            Command::OpenDetail { key } => Some(key),
            _ => None,
        })
        .collect();
    assert_eq!(opened, vec![&first, &last], "one read per stop: {sent:?}");
    for command in &sent {
        assert!(
            matches!(
                command,
                Command::Select { .. } | Command::OpenDetail { .. } | Command::CloseDetail
            ),
            "the walk sent {command:?}"
        );
    }
    let known: BTreeSet<&RecordedCall> = before.iter().collect();
    let mut gets = Vec::new();
    for call in &after[before.len()..] {
        if known.contains(call) || is_probe(call) {
            continue;
        }
        if is_external_secret_get(call) {
            gets.push(call.path.rsplit('/').next().unwrap_or_default().to_string());
            continue;
        }
        // The Events of the object read (one namespace, never a watch).
        assert!(
            call.path == format!("/api/v1/namespaces/{namespace}/events") && !call.watch,
            "the walk asked {call:?}"
        );
    }
    gets.sort();
    gets.dedup();
    let mut wanted = vec![first.name.clone(), last.name.clone()];
    wanted.sort();
    assert_eq!(gets, wanted, "never a row passed over");
    assert!(after.iter().all(|call| call.path != "/api/v1/secrets"));
    live.shutdown().expect("the live host stops");
}
