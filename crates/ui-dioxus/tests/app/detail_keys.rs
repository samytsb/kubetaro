//! The keyboard of the detail drawer and its logs, on the reducer: Enter, `d` and `l`
//! open the drawer, Escape closes it, the arrows and `d`/`l`/`w` move between the tabs,
//! Enter on a node of the chain opens the drawer of that object and ⌘[ comes back, and
//! in the logs j/k scroll, `/` searches, `n` and `N` move between matches, End follows
//! the end again; while the container selector has the focus, its letters stay its own
//! (`s` opens no shell).

use kd_api::detail::DetailTab;
use kd_api::rows::{ExternalSecretRow, PodRow};
use kd_api::view::{TableId, TableSnapshot};
use kd_api::{Command, Kind, ObjectKey};
use kd_ui_dioxus::chain::ChainFocus;
use kd_ui_dioxus::fixture::{self, detail_pod, detail_ui, pod_detail};
use kd_ui_dioxus::keys::{
    Effect, FocusTarget, KeyContext, KeyInput, KeyName, KeyOutcome, NavTable, close_detail,
    handle_key, log_scrolled, open_detail, select_tab, show_screen,
};
use kd_ui_dioxus::logs::{LINE_HEIGHT, LogsNav, bottom_scroll_top, start_pending_logs};
use kd_ui_dioxus::state::{ChainUi, Region, Screen, UiState};

/// The screen 2 view with its published selection (`checkout-api-7f9c4d-x2k8q`).
fn pods() -> TableSnapshot<PodRow> {
    fixture::screen_two_pods()
}

fn eso() -> TableSnapshot<ExternalSecretRow> {
    fixture::eso_external_secrets()
}

/// Presses a key with these logs and chain objects.
fn press_with(
    ui: &mut UiState,
    table: &dyn NavTable,
    input: KeyInput,
    logs: LogsNav<'_>,
    chain: &[(ChainFocus, ObjectKey)],
) -> KeyOutcome {
    let order: Vec<ChainFocus> = chain.iter().map(|(focus, _)| *focus).collect();
    handle_key(
        ui,
        &input,
        &KeyContext {
            table,
            picker: &[],
            picker_files: &[],
            chain_focus: &order,
            chain_objects: chain,
            chain_shown: !chain.is_empty(),
            chain_steps: &[],
            logs,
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
    )
}

fn press(ui: &mut UiState, input: KeyInput) -> KeyOutcome {
    press_with(ui, &pods(), input, LogsNav::default(), &[])
}

fn key(name: KeyName) -> KeyInput {
    KeyInput::plain(name)
}

fn sent(outcome: &KeyOutcome) -> Vec<Command> {
    outcome
        .effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Send { command, .. } => Some(command.clone()),
            _ => None,
        })
        .collect()
}

fn selected_pod() -> ObjectKey {
    ObjectKey::namespaced(Kind::Pod, "checkout", fixture::SELECTED_POD)
}

#[test]
fn enter_and_d_open_the_detail_of_the_selected_row() {
    for input in [key(KeyName::Enter), KeyInput::char("d")] {
        let mut ui = UiState::default();
        let outcome = press(&mut ui, input);
        assert!(outcome.handled);
        let key = pods().selected.clone().expect("a published selection");
        assert_eq!(
            sent(&outcome),
            vec![Command::OpenDetail { key: key.clone() }]
        );
        assert!(
            outcome
                .effects
                .contains(&Effect::Focus(FocusTarget::Detail))
        );
        let detail = ui.detail.as_ref().expect("the detail is open");
        assert_eq!(detail.key, key);
        assert_eq!(detail.tab, DetailTab::Overview);
        assert_eq!(ui.focus, Region::Detail);
        // The detail opens in the place of the list.
        assert_eq!(
            ui.available_regions(),
            vec![Region::Sidebar, Region::Detail]
        );
        assert!(!ui.pane_visible());
    }
}

#[test]
fn the_logs_of_a_workload_start_on_every_pod_then_on_the_one_chosen() {
    use kd_api::detail::{DetailSummary, WorkloadPods};
    use kd_api::resources::ResourceId;
    let kind = Kind::Resource(ResourceId::of("apps", "deployments"));
    let key = ObjectKey::namespaced(kind, "payments", "checkout");
    let mut ui = fixture::detail_ui(key.clone(), DetailTab::Overview);
    let logs = |ui: &mut UiState| ui.detail.as_mut().map(|detail| detail.logs.clone());
    press(&mut ui, KeyInput::char("l"));
    assert_eq!(
        ui.detail.as_ref().map(|detail| detail.tab),
        Some(DetailTab::Logs)
    );
    assert!(logs(&mut ui).is_some_and(|logs| logs.start_pending));
    let view = |container: Option<&str>| {
        let mut view = fixture::resource_detail(key.clone(), Vec::new(), None);
        if let DetailSummary::Resource(summary) = &mut view.summary {
            summary.pods = Some(Box::new(WorkloadPods {
                default_container: container.map(str::to_string),
                ..WorkloadPods::default()
            }));
        }
        view
    };
    // Its containers are not known yet: the start waits for them.
    assert_eq!(start_pending_logs(&mut ui, Some(&view(None))), None);
    assert!(logs(&mut ui).is_some_and(|logs| logs.start_pending));
    let start = |object: ObjectKey| Command::StartLogs {
        object,
        container: "app".to_string(),
        previous: false,
        follow: true,
    };
    assert_eq!(
        start_pending_logs(&mut ui, Some(&view(Some("app")))),
        Some(start(key.clone()))
    );
    // One of its Pods: a session on that Pod.
    if let Some(detail) = ui.detail.as_mut() {
        detail.logs.pod = Some("checkout-7d9f8b6c5-k2x9p".to_string());
        detail.logs.start_pending = true;
    }
    assert_eq!(
        start_pending_logs(&mut ui, Some(&view(Some("app")))),
        Some(start(ObjectKey::namespaced(
            Kind::Pod,
            "payments",
            "checkout-7d9f8b6c5-k2x9p"
        )))
    );
}

/// After an engine rebuild the first view of the detail is empty: the object is not read again
/// yet. A log that was open does not wait for it, nor one that has no container yet give up.
#[test]
fn a_log_still_opens_when_the_first_view_does_not_find_its_pod() {
    use kd_api::detail::{DetailPresence, DetailSummary};
    let mut not_found = pod_detail();
    not_found.presence = DetailPresence::NotFound;
    not_found.summary = DetailSummary::Empty;
    let waits = |ui: &UiState| ui.detail.as_ref().map(|detail| detail.logs.start_pending);
    let pending = |container: Option<&str>| {
        let mut ui = fixture::detail_ui(fixture::detail_pod(), DetailTab::Logs);
        let detail = ui.detail.as_mut().expect("a detail");
        detail.logs.container = container.map(str::to_string);
        detail.logs.previous = false;
        detail.logs.start_pending = true;
        ui
    };
    let start = |container: &str, previous: bool| {
        Some(Command::StartLogs {
            object: fixture::detail_pod(),
            container: container.to_string(),
            previous,
            follow: true,
        })
    };

    // Its container is chosen: nothing of the view is needed.
    for view in [Some(&not_found), None] {
        let mut ui = pending(Some("envoy"));
        assert_eq!(start_pending_logs(&mut ui, view), start("envoy", false));
        assert_eq!(waits(&ui), Some(false));
        assert_eq!(start_pending_logs(&mut ui, view), None, "sent once");
    }

    // The default container comes with the Pod.
    let mut ui = pending(None);
    assert_eq!(start_pending_logs(&mut ui, Some(&not_found)), None);
    assert_eq!(waits(&ui), Some(true));
    let app = fixture::DETAIL_APP_CONTAINER;
    assert_eq!(
        start_pending_logs(&mut ui, Some(&pod_detail())),
        start(app, true)
    );

    // What is found and has no Pod opens no log.
    let secret = ObjectKey::namespaced(Kind::Secret, "payments", "tls");
    let mut ui = pending(None);
    ui.detail.as_mut().expect("a detail").key = secret.clone();
    let mut found = pod_detail();
    found.key = secret;
    found.summary = DetailSummary::Other;
    assert_eq!(start_pending_logs(&mut ui, Some(&found)), None);
    assert_eq!(waits(&ui), Some(false));
}

#[test]
fn l_opens_a_pod_on_its_logs_and_waits_for_its_default_container() {
    let mut ui = UiState::default();
    let outcome = press(&mut ui, KeyInput::char("l"));
    assert!(outcome.handled);
    let detail = ui.detail.as_ref().unwrap();
    assert_eq!(detail.tab, DetailTab::Logs);
    assert!(detail.logs.start_pending);
    // The StartLogs goes once the detail of the Pod is there: its default container,
    // with "Précédent" on since it restarted and waits.
    let mut view = pod_detail();
    view.key = detail.key.clone();
    let command = start_pending_logs(&mut ui, Some(&view));
    assert_eq!(
        command,
        Some(Command::StartLogs {
            object: view.key.clone(),
            container: fixture::DETAIL_APP_CONTAINER.to_string(),
            previous: true,
            follow: true,
        })
    );
    assert!(!ui.detail.as_ref().unwrap().logs.start_pending);
    assert_eq!(start_pending_logs(&mut ui, Some(&view)), None, "sent once");

    // On an ExternalSecret, l does nothing.
    let mut ui = UiState {
        screen: Screen::ExternalSecrets,
        ..UiState::default()
    };
    let table = eso();
    let first = table.rows.get(0).unwrap().key.clone();
    ui.external_secrets.pending_selection = Some(kd_ui_dioxus::state::PendingSelection {
        key: Some(first),
        sent_at_view_gen: table.view_gen,
    });
    let outcome = press_with(
        &mut ui,
        &table,
        KeyInput::char("l"),
        LogsNav::default(),
        &[],
    );
    assert!(!outcome.handled);
    assert!(ui.detail.is_none());
    let outcome = press_with(
        &mut ui,
        &table,
        KeyInput::char("d"),
        LogsNav::default(),
        &[],
    );
    assert!(outcome.handled);
    assert_eq!(
        ui.detail.as_ref().map(|detail| detail.key.kind),
        Some(Kind::ExternalSecret)
    );
}

#[test]
fn escape_closes_the_detail_and_goes_back_to_the_row() {
    let mut ui = UiState::default();
    press(&mut ui, KeyInput::char("d"));
    let outcome = press(&mut ui, key(KeyName::Escape));
    assert!(outcome.handled);
    assert_eq!(sent(&outcome), vec![Command::CloseDetail]);
    assert!(outcome.effects.contains(&Effect::Focus(FocusTarget::Table)));
    assert!(ui.detail.is_none());
    assert_eq!(ui.focus, Region::Table);
    // The selection of the table is untouched.
    assert_eq!(
        ui.pods.displayed_selection(pods().selected.as_ref()),
        Some(selected_pod())
    );
}

#[test]
fn the_arrows_and_letters_move_between_the_tabs() {
    let mut ui = detail_ui(detail_pod(), DetailTab::Overview);
    let tab = |ui: &UiState| ui.detail.as_ref().unwrap().tab;
    // The tabs in order: Overview, Why, Events, Logs, YAML. The arrows pass over Why
    // without asking for the chain (a chain request widens the Secret/ConfigMap
    // watches): nothing is sent until `w`, Enter or a click asks for it.
    let outcome = press(&mut ui, key(KeyName::ArrowRight));
    assert_eq!(tab(&ui), DetailTab::Why);
    assert_eq!(outcome.effects, Vec::new(), "→ onto Why sends nothing");
    let outcome = press(&mut ui, key(KeyName::ArrowRight));
    assert_eq!(tab(&ui), DetailTab::Events);
    assert_eq!(outcome.effects, Vec::new());
    for _ in 0..3 {
        let outcome = press(&mut ui, key(KeyName::ArrowLeft));
        assert_eq!(sent(&outcome), Vec::new(), "← over Why sends nothing");
    }
    assert_eq!(tab(&ui), DetailTab::Overview, "stays on the first tab");

    // w: Why asks for the chain of the object, and keeps the list's to restore.
    ui.chain = ChainUi {
        start: Some(selected_pod()),
        request_sent: true,
        ..ChainUi::default()
    };
    let outcome = press(&mut ui, KeyInput::char("w"));
    assert_eq!(tab(&ui), DetailTab::Why);
    assert_eq!(
        sent(&outcome),
        vec![Command::RequestChain {
            start: detail_pod()
        }]
    );
    // y copies the chain of the Why tab, as in the panel.
    let chain = [(ChainFocus::Node(0), detail_pod())];
    let outcome = press_with(
        &mut ui,
        &pods(),
        KeyInput::char("y"),
        LogsNav::default(),
        &chain,
    );
    assert_eq!(
        outcome.effects,
        vec![Effect::CopyChain(kd_ui_dioxus::chain::CopyFormat::Markdown)]
    );
    // Its "Copié" note goes away with the tab.
    ui.chain.copied = Some(kd_ui_dioxus::chain::CopyFormat::Markdown);

    // l: Logs, the session waits for the detail.
    press(&mut ui, KeyInput::char("l"));
    assert_eq!(tab(&ui), DetailTab::Logs);
    assert!(ui.detail.as_ref().unwrap().logs.start_pending);
    assert_eq!(ui.chain.copied, None);

    // ArrowRight: Files, which the arrows pass over without reading a folder.
    let outcome = press(&mut ui, key(KeyName::ArrowRight));
    assert_eq!(tab(&ui), DetailTab::Files);
    assert_eq!(outcome.effects, Vec::new());
    assert!(!ui.detail.as_ref().unwrap().files.open);

    // ArrowRight: YAML (the last tab) asks for the YAML; leaving it forgets it was
    // asked.
    let outcome = press(&mut ui, key(KeyName::ArrowRight));
    assert_eq!(tab(&ui), DetailTab::Yaml);
    assert_eq!(
        sent(&outcome),
        vec![Command::RequestYaml { key: detail_pod() }]
    );
    press(&mut ui, KeyInput::char("d"));
    assert_eq!(tab(&ui), DetailTab::Overview);
    assert!(!ui.detail.as_ref().unwrap().yaml_requested);

    // Escape: the chain of the list comes back as it was, asked for again.
    let outcome = press(&mut ui, key(KeyName::Escape));
    assert_eq!(sent(&outcome), vec![Command::CloseDetail]);
    assert_eq!(ui.chain.start, Some(selected_pod()));
    assert!(!ui.chain.request_sent);
}

/// Enter on a node of the chain of the Why tab opens the drawer of that object (over
/// its own list when it has one; a SecretStore has none here); ⌘[ comes back to the
/// drawer of the Pod (on its Overview: the history keeps places, not tabs).
#[test]
fn enter_on_a_chain_node_opens_its_drawer_and_cmd_bracket_comes_back() {
    let store = ObjectKey::namespaced(Kind::SecretStore, "payments", "vault-backend");
    let chain = [
        (ChainFocus::Node(0), store.clone()),
        (ChainFocus::Node(1), selected_pod()),
    ];
    let mut ui = UiState::default();
    press(&mut ui, KeyInput::char("w"));
    assert_eq!(
        ui.detail.as_ref().map(|detail| (&detail.key, detail.tab)),
        Some((&selected_pod(), DetailTab::Why))
    );
    ui.chain.cursor = Some(ChainFocus::Node(0));
    let outcome = press_with(
        &mut ui,
        &pods(),
        key(KeyName::Enter),
        LogsNav::default(),
        &chain,
    );
    assert_eq!(
        sent(&outcome),
        vec![Command::OpenDetail { key: store.clone() }]
    );
    assert_eq!(
        ui.detail.as_ref().map(|detail| detail.key.clone()),
        Some(store)
    );
    assert_eq!(ui.screen, Screen::Pods);
    assert_eq!(ui.focus, Region::Detail);
    // A SecretStore has no Why and no Logs.
    let outcome = press(&mut ui, KeyInput::char("w"));
    assert!(sent(&outcome).is_empty());
    let mut back = KeyInput::char("[");
    back.command = true;
    let outcome = press(&mut ui, back);
    assert!(outcome.handled);
    assert_eq!(
        ui.detail.as_ref().map(|detail| (&detail.key, detail.tab)),
        Some((&selected_pod(), DetailTab::Overview))
    );
}

#[test]
fn j_and_k_scroll_the_logs_and_scrolling_up_stops_following() {
    let mut ui = detail_ui(detail_pod(), DetailTab::Logs);
    let matches: Vec<usize> = Vec::new();
    let nav = LogsNav {
        line_count: 1_000,
        last_seq: 1_000,
        matches: &matches,
        layout: None,
    };
    let bottom = bottom_scroll_top(
        1_000,
        ui.detail.as_ref().unwrap().logs.viewport_height,
        LINE_HEIGHT,
    );
    let outcome = press_with(&mut ui, &pods(), KeyInput::char("k"), nav, &[]);
    assert!(outcome.handled);
    assert_eq!(
        outcome.effects,
        vec![Effect::ScrollLogs(bottom - LINE_HEIGHT)]
    );
    let logs = &ui.detail.as_ref().unwrap().logs;
    assert_eq!(logs.scrolled_up_at, Some(1_000));
    assert!(!logs.following());

    press_with(&mut ui, &pods(), key(KeyName::Home), nav, &[]);
    assert_eq!(ui.detail.as_ref().unwrap().logs.scroll_top, 0.0);
    press_with(&mut ui, &pods(), KeyInput::char("j"), nav, &[]);
    assert_eq!(ui.detail.as_ref().unwrap().logs.scroll_top, LINE_HEIGHT);
    // End follows the end again.
    let outcome = press_with(&mut ui, &pods(), key(KeyName::End), nav, &[]);
    assert_eq!(outcome.effects, vec![Effect::ScrollLogs(bottom)]);
    assert!(ui.detail.as_ref().unwrap().logs.following());
}

#[test]
fn a_scroll_up_in_the_webview_stops_following_and_the_end_resumes() {
    let mut ui = detail_ui(detail_pod(), DetailTab::Logs);
    // The UI scrolled to the end: still following.
    log_scrolled(&mut ui, 900.0, true, 80);
    assert!(ui.detail.as_ref().unwrap().logs.following());
    // The user moved up.
    log_scrolled(&mut ui, 600.0, false, 85);
    assert_eq!(ui.detail.as_ref().unwrap().logs.scrolled_up_at, Some(85));
    // Moving down without reaching the end keeps the count from where it stopped.
    log_scrolled(&mut ui, 700.0, false, 90);
    assert_eq!(ui.detail.as_ref().unwrap().logs.scrolled_up_at, Some(85));
    // Back at the end.
    log_scrolled(&mut ui, 1_000.0, true, 95);
    assert!(ui.detail.as_ref().unwrap().logs.following());
}

#[test]
fn slash_searches_the_logs_and_n_moves_between_matches() {
    let mut ui = detail_ui(detail_pod(), DetailTab::Logs);
    let matches = vec![10, 400, 900];
    let nav = LogsNav {
        line_count: 1_000,
        last_seq: 1_000,
        matches: &matches,
        layout: None,
    };
    let outcome = press_with(&mut ui, &pods(), KeyInput::char("/"), nav, &[]);
    assert_eq!(outcome.effects, vec![Effect::Focus(FocusTarget::LogSearch)]);
    assert!(ui.detail.as_ref().unwrap().logs.search.focused);
    // Typed keys go to the field, j included.
    let outcome = press_with(&mut ui, &pods(), KeyInput::char("j"), nav, &[]);
    assert!(!outcome.handled);
    ui.detail.as_mut().unwrap().logs.search.draft = "error".into();
    // Enter: next match, Shift+Enter: previous, both scroll to it.
    let outcome = press_with(&mut ui, &pods(), key(KeyName::Enter), nav, &[]);
    assert_eq!(ui.detail.as_ref().unwrap().logs.search.current, 1);
    assert!(matches!(
        outcome.effects.as_slice(),
        [Effect::ScrollLogs(_)]
    ));
    let shift_enter = KeyInput {
        shift: true,
        ..key(KeyName::Enter)
    };
    press_with(&mut ui, &pods(), shift_enter, nav, &[]);
    assert_eq!(ui.detail.as_ref().unwrap().logs.search.current, 0);
    // Escape in the field clears it and gives the focus back to the detail.
    let outcome = press_with(&mut ui, &pods(), key(KeyName::Escape), nav, &[]);
    assert_eq!(outcome.effects, vec![Effect::Focus(FocusTarget::Detail)]);
    assert!(ui.detail.is_some(), "the first Escape stays in the detail");
    assert!(ui.detail.as_ref().unwrap().logs.search.draft.is_empty());

    // n and N outside the field, wrapping around.
    ui.detail.as_mut().unwrap().logs.search.draft = "error".into();
    press_with(&mut ui, &pods(), KeyInput::char("N"), nav, &[]);
    assert_eq!(ui.detail.as_ref().unwrap().logs.search.current, 2);
    press_with(&mut ui, &pods(), KeyInput::char("n"), nav, &[]);
    assert_eq!(ui.detail.as_ref().unwrap().logs.search.current, 0);
    assert!(!ui.detail.as_ref().unwrap().logs.following());
}

#[test]
fn the_sidebar_closes_the_detail_and_shows_its_table() {
    let mut ui = UiState::default();
    press(&mut ui, KeyInput::char("d"));
    let effects = show_screen(&mut ui, Screen::ExternalSecrets);
    assert!(effects.contains(&Effect::Send {
        table: TableId::Pods,
        command: Command::CloseDetail,
    }));
    assert!(ui.detail.is_none());
    assert_eq!(ui.screen, Screen::ExternalSecrets);
    assert!(close_detail(&mut ui).is_empty(), "nothing left to close");
}

#[test]
fn opening_another_object_from_the_detail_keeps_the_way_back() {
    let mut ui = UiState {
        chain: ChainUi {
            start: Some(selected_pod()),
            request_sent: true,
            ..ChainUi::default()
        },
        ..UiState::default()
    };
    open_detail(&mut ui, TableId::Pods, selected_pod(), DetailTab::Why);
    let store = ObjectKey::namespaced(Kind::SecretStore, "payments", "vault-backend");
    let effects = open_detail(&mut ui, TableId::Pods, store.clone(), DetailTab::Overview);
    assert!(effects.contains(&Effect::Send {
        table: TableId::Pods,
        command: Command::OpenDetail { key: store },
    }));
    let detail = ui.detail.as_ref().unwrap();
    assert_eq!(detail.return_focus, Region::Table);
    assert!(detail.saved_chain.is_some());
    close_detail(&mut ui);
    assert_eq!(ui.focus, Region::Table);
    assert_eq!(ui.chain.start, Some(selected_pod()));
}

#[test]
fn the_container_selector_keeps_its_letters_and_s_opens_no_shell() {
    let mut ui = detail_ui(detail_pod(), DetailTab::Logs);
    // A click on the selector focuses it (`onfocus` of `ui::logs_tab`).
    ui.detail.as_mut().unwrap().logs.container_focused = true;
    // Typing `s` jumps to the `sidecar` container: no shell, no shortcut.
    for letter in ["s", "j", "k", "d", "l", "w", "n", "N", "/", "y"] {
        let outcome = press(&mut ui, KeyInput::char(letter));
        assert!(!outcome.handled, "{letter} goes to the selector");
        assert!(outcome.effects.is_empty(), "{letter}");
    }
    for name in [KeyName::ArrowDown, KeyName::ArrowLeft, KeyName::End] {
        assert!(!press(&mut ui, key(name.clone())).handled, "{name:?}");
    }
    assert!(ui.protected.exec_pending.is_none(), "no shell");
    let detail = ui.detail.as_ref().unwrap();
    assert_eq!(detail.tab, DetailTab::Logs);
    assert!(!detail.logs.search.focused);
    // Once it lost the focus (`onblur`), `s` opens the shell again.
    ui.detail.as_mut().unwrap().logs.container_focused = false;
    assert!(press(&mut ui, KeyInput::char("s")).handled);
    assert_eq!(ui.protected.exec_pending, Some(detail_pod()));
}

#[test]
fn escape_keeps_closing_the_detail_from_the_container_selector() {
    let mut ui = detail_ui(detail_pod(), DetailTab::Logs);
    ui.detail.as_mut().unwrap().logs.container_focused = true;
    let outcome = press(&mut ui, key(KeyName::Escape));
    assert!(outcome.handled);
    assert!(ui.detail.is_none());
    assert_eq!(ui.focus, Region::Table);
    // Another tab drops the selector, and its focus with it.
    let mut ui = detail_ui(detail_pod(), DetailTab::Logs);
    ui.detail.as_mut().unwrap().logs.container_focused = true;
    select_tab(&mut ui, TableId::Pods, DetailTab::Overview);
    assert!(!ui.detail.as_ref().unwrap().logs.container_focused);
}

#[test]
fn on_why_reached_with_the_arrows_w_or_enter_asks_for_the_chain_once() {
    for ask in [KeyInput::char("w"), key(KeyName::Enter)] {
        let mut ui = detail_ui(detail_pod(), DetailTab::Overview);
        let outcome = press(&mut ui, key(KeyName::ArrowRight));
        assert_eq!(outcome.effects, Vec::new());
        assert!(!kd_ui_dioxus::keys::why_requested(&ui));
        let outcome = press(&mut ui, ask.clone());
        assert!(outcome.handled);
        assert_eq!(
            sent(&outcome),
            vec![Command::RequestChain {
                start: detail_pod()
            }]
        );
        assert!(kd_ui_dioxus::keys::why_requested(&ui));
        // Asked once: `w` again sends nothing.
        let outcome = press(&mut ui, KeyInput::char("w"));
        assert_eq!(sent(&outcome), Vec::new());
        // Leaving and coming back with the arrows: the chain is there, nothing sent.
        press(&mut ui, key(KeyName::ArrowLeft));
        let outcome = press(&mut ui, key(KeyName::ArrowRight));
        assert_eq!(sent(&outcome), Vec::new());
    }
}

#[test]
fn e_v_l_o_and_w_pick_their_tab() {
    let mut ui = detail_ui(detail_pod(), DetailTab::Overview);
    let tab = |ui: &UiState| ui.detail.as_ref().unwrap().tab;
    for (letter, wanted) in [
        ("e", DetailTab::Events),
        ("v", DetailTab::Yaml),
        ("l", DetailTab::Logs),
        ("w", DetailTab::Why),
        ("o", DetailTab::Overview),
        ("w", DetailTab::Why),
        ("d", DetailTab::Overview),
    ] {
        let outcome = press(&mut ui, KeyInput::char(letter));
        assert!(outcome.handled, "{letter}");
        assert_eq!(tab(&ui), wanted, "{letter}");
    }
    // An ExternalSecret has no Logs: `l` stays on its tab.
    let mut ui = detail_ui(fixture::external_secret_detail().key, DetailTab::Overview);
    press(&mut ui, KeyInput::char("l"));
    assert_eq!(tab(&ui), DetailTab::Overview);
}

#[test]
fn escape_closes_the_more_menu_first_and_the_detail_stays() {
    let mut ui = detail_ui(detail_pod(), DetailTab::Overview);
    ui.detail.as_mut().unwrap().menu = true;
    let outcome = press(&mut ui, key(KeyName::Escape));
    assert!(outcome.handled);
    assert!(ui.detail.is_some(), "the detail stays");
    assert!(!ui.detail.as_ref().unwrap().menu, "the menu closed");
    assert_eq!(sent(&outcome), Vec::new());
    // A second Escape closes the detail.
    let outcome = press(&mut ui, key(KeyName::Escape));
    assert!(ui.detail.is_none());
    assert_eq!(sent(&outcome), vec![Command::CloseDetail]);

    // The menu open over the focused search of the logs: Escape closes the menu first;
    // the search keeps its text and its focus.
    let mut ui = detail_ui(detail_pod(), DetailTab::Logs);
    {
        let detail = ui.detail.as_mut().unwrap();
        detail.menu = true;
        detail.logs.search.focused = true;
        detail.logs.search.draft = "OOM".to_string();
    }
    let outcome = press(&mut ui, key(KeyName::Escape));
    assert!(outcome.handled);
    let detail = ui.detail.as_ref().expect("the detail stays");
    assert!(!detail.menu, "the menu closed");
    assert_eq!(detail.logs.search.draft, "OOM");
    assert!(detail.logs.search.focused);
    assert_eq!(outcome.effects, vec![Effect::Focus(FocusTarget::LogSearch)]);
    // Then Escape clears the search, then closes the detail.
    press(&mut ui, key(KeyName::Escape));
    let detail = ui.detail.as_ref().expect("the detail stays");
    assert_eq!(detail.logs.search.draft, "");
    press(&mut ui, key(KeyName::Escape));
    assert!(ui.detail.is_none());
}

#[test]
fn the_window_shortcuts_wait_while_the_more_menu_is_open() {
    // The detail opened from its row: ⌘[ would go back to the list.
    let mut ui = UiState::default();
    press(&mut ui, key(KeyName::Enter));
    assert!(ui.detail.is_some());
    ui.detail.as_mut().unwrap().menu = true;
    // ⌘[ does not leave the detail under the open menu.
    let mut back = KeyInput::char("[");
    back.command = true;
    let outcome = press(&mut ui, back);
    assert!(outcome.handled);
    assert!(ui.detail.is_some(), "the detail stays");
    assert!(ui.detail.as_ref().unwrap().menu, "the menu stays");
    assert_eq!(sent(&outcome), Vec::new());
    // ⌘K opens no palette over it, nor does ⌘O open the picker.
    let mut palette = KeyInput::char("k");
    palette.command = true;
    press(&mut ui, palette);
    assert!(!ui.palette.open);
    let mut picker = KeyInput::char("o");
    picker.command = true;
    press(&mut ui, picker);
    assert!(!ui.picker.open);
    // Once it closed, ⌘K works.
    press(&mut ui, key(KeyName::Escape));
    let mut palette = KeyInput::char("k");
    palette.command = true;
    press(&mut ui, palette);
    assert!(ui.palette.open);
}

#[test]
fn the_more_menu_closes_when_the_focus_leaves_the_detail() {
    let command = |text: &str| {
        let mut input = KeyInput::char(text);
        input.command = true;
        input
    };
    // Tab to the sidebar: the menu closes with the move, ⌘K opens the palette there.
    let mut ui = detail_ui(detail_pod(), DetailTab::Overview);
    ui.detail.as_mut().unwrap().menu = true;
    press(&mut ui, key(KeyName::Tab));
    assert_ne!(ui.focus, Region::Detail);
    assert!(!ui.detail.as_ref().unwrap().menu, "the menu closed");
    press(&mut ui, key(KeyName::Escape));
    assert!(ui.detail.is_some(), "the detail stays");
    press(&mut ui, command("k"));
    assert!(ui.palette.open, "⌘K works again");
    // ⌘1 (the sidebar), then ⌘[ and ? work there.
    let mut ui = detail_ui(detail_pod(), DetailTab::Overview);
    ui.detail.as_mut().unwrap().menu = true;
    press(&mut ui, KeyInput::command_digit(1));
    assert_eq!(ui.focus, Region::Sidebar);
    assert!(!ui.detail.as_ref().unwrap().menu, "the menu closed");
    press(&mut ui, KeyInput::char("?"));
    assert!(ui.shortcuts_open, "? opens the sheet");
    // A click on the sidebar (its focus handler) closes the menu too.
    let mut ui = detail_ui(detail_pod(), DetailTab::Overview);
    ui.detail.as_mut().unwrap().menu = true;
    kd_ui_dioxus::keys::focus_region(&mut ui, Region::Sidebar);
    assert!(!ui.detail.as_ref().unwrap().menu);
    // A menu left open while the focus is elsewhere closes on Escape, wherever the
    // focus is; the shortcuts come back (the detail opened from its row: ⌘[ goes back).
    let mut ui = UiState::default();
    press(&mut ui, key(KeyName::Enter));
    assert!(ui.detail.is_some());
    ui.detail.as_mut().unwrap().menu = true;
    ui.focus = Region::Sidebar;
    let outcome = press(&mut ui, key(KeyName::Escape));
    assert!(outcome.handled);
    assert!(!ui.detail.as_ref().unwrap().menu, "Escape closed the menu");
    assert!(ui.detail.is_some(), "the detail stays");
    assert_eq!(ui.focus, Region::Sidebar);
    press(&mut ui, command("["));
    assert!(ui.detail.is_none(), "⌘[ leaves the detail");
    // The menu of the issue pane: the focus moving to the sidebar closes it.
    let mut ui = fixture::issues_ui();
    ui.pane.menu = true;
    kd_ui_dioxus::keys::focus_region(&mut ui, Region::Sidebar);
    assert!(!ui.pane.menu);
}

#[test]
fn shift_e_shows_the_errors_only_then_every_line_and_moves_to_the_first_match() {
    use kd_ui_dioxus::logs::LevelFilter;
    let mut ui = detail_ui(detail_pod(), DetailTab::Logs);
    let level = |ui: &UiState| ui.detail.as_ref().unwrap().logs.level;
    ui.detail.as_mut().unwrap().logs.search.current = 4;
    let outcome = press(&mut ui, KeyInput::char("E"));
    assert!(outcome.handled);
    assert_eq!(level(&ui), LevelFilter::Error);
    assert_eq!(ui.detail.as_ref().unwrap().logs.search.current, 0);
    // As a click on the level control: the view goes to the end it follows, then to the first
    // match of the lines now shown, once the buffer follows the filter. The lines have the
    // keyboard: no ring is left on the level that was clicked before.
    let end = Effect::ScrollLogs(kd_ui_dioxus::logs::FOLLOW_END_SCROLL);
    let lines = Effect::Focus(FocusTarget::Detail);
    assert_eq!(outcome.effects, vec![end, Effect::ShowLogMatch, lines]);
    press(&mut ui, KeyInput::char("E"));
    assert_eq!(level(&ui), LevelFilter::All);
}

/// ⌘[ comes back through the drawers the user opened, then closes the drawer with the
/// row still selected; the namespace of the eyebrow sets the namespace of every list,
/// the drawer staying open.
#[test]
fn cmd_bracket_comes_back_to_the_same_row_and_the_namespace_sets_the_lists() {
    use kd_ui_dioxus::keys::drawer_namespace;
    let pods = pods();
    let row = pods.selected.clone().expect("a published selection");
    let mut back = KeyInput::char("[");
    back.command = true;
    // Enter on the selected row, then a related object from its drawer.
    let mut ui = UiState::default();
    press(&mut ui, key(KeyName::Enter));
    let secret = ObjectKey::namespaced(Kind::Secret, "checkout", "db-credentials");
    open_detail(&mut ui, TableId::Pods, secret.clone(), DetailTab::Overview);
    // ⌘[: back to the drawer of the row.
    let outcome = press(&mut ui, back.clone());
    assert!(outcome.effects.contains(&Effect::Send {
        table: TableId::Pods,
        command: Command::OpenDetail { key: row.clone() }
    }));
    assert_eq!(
        ui.detail.as_ref().map(|detail| detail.key.clone()),
        Some(row.clone())
    );
    // ⌘[ again: the drawer closes, the row still selected, the focus on the list.
    let outcome = press(&mut ui, back);
    assert!(ui.detail.is_none());
    assert_eq!(ui.screen, Screen::Pods);
    assert_eq!(ui.focus, Region::Table);
    assert!(sent(&outcome).contains(&Command::CloseDetail));
    assert_eq!(
        ui.pods.displayed_selection(pods.selected.as_ref()),
        Some(row.clone())
    );

    // The namespace of the eyebrow: the namespace of every list, the drawer stays.
    press(&mut ui, key(KeyName::Enter));
    let effects = drawer_namespace(&mut ui, Screen::Pods, "checkout".to_string());
    assert!(ui.detail.is_some());
    assert!(effects.contains(&Effect::Send {
        table: TableId::Pods,
        command: Command::SetNamespace {
            table: TableId::Pods,
            namespace: kd_api::view::NamespaceFilter::one("checkout")
        }
    }));
    assert_eq!(
        ui.namespace.single(),
        Some("checkout"),
        "the namespace of every list"
    );
}

/// 300 log lines with "needle" on every tenth; the lines in `long` carry `length`
/// characters more (a burst of long lines before a match).
fn needle_lines(long: std::ops::Range<usize>, length: usize) -> kd_ui_dioxus::logs::LogBuffer {
    use kd_api::detail::{LogLine, LogTarget};
    let mut buffer = kd_ui_dioxus::logs::LogBuffer::default();
    let target = LogTarget {
        object: ObjectKey::namespaced(Kind::Pod, "checkout", "checkout-api-7f9c4d-x2k8q"),
        container: "api".to_string(),
        previous: false,
    };
    let lines = (0..300)
        .map(|index| {
            let mut text = if index % 10 == 0 {
                format!("INFO needle {index}")
            } else {
                format!("INFO line {index}")
            };
            if long.contains(&index) {
                text.push(' ');
                text.push_str(&"x".repeat(length));
            }
            LogLine {
                seq: index as u64 + 1,
                at: None,
                text,
                truncated: false,
                pod: None,
            }
        })
        .collect();
    buffer.apply_lines(1, &target, lines, 0);
    buffer.set_view(kd_ui_dioxus::logs::LevelFilter::All, "needle");
    buffer
}

#[test]
fn with_wrap_on_the_matches_land_in_their_rows_whatever_the_rows_before() {
    use kd_ui_dioxus::keys::{log_text_measured, toggle_wrap};
    use kd_ui_dioxus::logs::WrapMeasure;
    // Every line short, a burst of 4-row lines just before the match, a burst of
    // 11-row lines: the match a third down the view in each case.
    for (long, length) in [(0..0, 0), (145..160, 500), (130..160, 1_400)] {
        let buffer = needle_lines(long.clone(), length);
        let mut ui = detail_ui(detail_pod(), DetailTab::Logs);
        let viewport = 669.0;
        {
            let logs = &mut ui.detail.as_mut().unwrap().logs;
            logs.viewport_height = viewport;
            logs.search.draft = "needle".to_string();
            logs.scrolled_up_at = Some(300);
        }
        // Wrap on: one row per line until the webview measures the text column and
        // the advance of a character (SF Mono 12 px in a 1 440 px window).
        toggle_wrap(&mut ui, &buffer);
        assert!(ui.detail.as_ref().unwrap().logs.wrap);
        assert_eq!(ui.detail.as_ref().unwrap().logs.wrap_geometry(), None);
        log_text_measured(&mut ui, WrapMeasure::TextWidth(1_040.0), &buffer);
        assert_eq!(ui.detail.as_ref().unwrap().logs.wrap_geometry(), None);
        log_text_measured(&mut ui, WrapMeasure::Advance(7.42), &buffer);
        // A measure under a tenth of a pixel, or not a size, changes nothing.
        assert!(log_text_measured(&mut ui, WrapMeasure::Advance(7.45), &buffer).is_empty());
        assert!(log_text_measured(&mut ui, WrapMeasure::TextWidth(f64::NAN), &buffer).is_empty());
        let geometry = ui.detail.as_ref().unwrap().logs.wrap_geometry();
        assert_eq!(geometry.map(|geometry| geometry.text_width), Some(1_040.0));
        let lines = buffer.nav_lines_in(geometry);
        let layout = &lines.layout;
        let mut top = None;
        for _ in 0..16 {
            let outcome = press_with(&mut ui, &pods(), KeyInput::char("n"), lines.nav(), &[]);
            top = outcome.effects.iter().find_map(|effect| match effect {
                Effect::ScrollLogs(top) => Some(*top),
                _ => None,
            });
        }
        assert_eq!(ui.detail.as_ref().unwrap().logs.search.current, 16);
        let top = top.expect("a scroll to the match");
        // The window drawn holds line 160, whose row starts a third down the view.
        let window = layout.window(top, viewport);
        assert!(window.start <= 160 && 160 < window.start + window.len);
        let drawn: f64 = window.top_spacer()
            + (window.start..160)
                .map(|index| layout.height_of(index))
                .sum::<f64>();
        assert!(
            (drawn - top - viewport / 3.0).abs() < 0.01,
            "{long:?}: line 160 at {drawn}, view at {top}"
        );
        assert!(drawn + layout.height_of(160) <= top + viewport);
    }
    // Wrap off again: one row per line, the line read stays where it is.
    let buffer = needle_lines(145..160, 500);
    let mut ui = detail_ui(detail_pod(), DetailTab::Logs);
    {
        let logs = &mut ui.detail.as_mut().unwrap().logs;
        logs.viewport_height = 669.0;
        logs.scrolled_up_at = Some(300);
        logs.wrap = true;
        logs.text_width = 1_040.0;
        logs.advance = 7.42;
        logs.scroll_top = 4_000.0;
    }
    // The line a third down is in the burst of long lines.
    let wrapped = buffer.row_layout(ui.detail.as_ref().unwrap().logs.wrap_geometry());
    let read = wrapped.index_at(4_000.0 + 223.0);
    assert!((145..160).contains(&read), "{read}");
    let offset = wrapped.top_of(read) - 4_000.0;
    let effects = toggle_wrap(&mut ui, &buffer);
    let logs = &ui.detail.as_ref().unwrap().logs;
    assert!(!logs.wrap);
    assert_eq!(effects, vec![Effect::ScrollLogs(logs.scroll_top)]);
    assert_eq!(read as f64 * LINE_HEIGHT - logs.scroll_top, offset);
}

/// The webview keeps its offset when the lines change: past the end of fewer or lower rows,
/// the page is empty.
#[test]
fn what_changes_the_rows_of_a_followed_log_goes_back_to_its_end() {
    use kd_ui_dioxus::keys::{
        log_area_resized, log_text_measured, set_log_level, toggle_errors_only, toggle_wrap,
    };
    use kd_ui_dioxus::logs::{FOLLOW_END_SCROLL, LevelFilter, WrapMeasure};
    let buffer = needle_lines(145..160, 500);
    let end = vec![Effect::ScrollLogs(FOLLOW_END_SCROLL)];
    let mut ui = detail_ui(detail_pod(), DetailTab::Logs);
    let ui = &mut ui;
    assert_eq!(log_area_resized(ui, 669.0), end, "the area has its height");
    assert_eq!(log_area_resized(ui, 669.0), [], "the same one");
    assert_eq!(toggle_wrap(ui, &buffer), end, "\"Wrap\" on");
    let _ = log_text_measured(ui, WrapMeasure::TextWidth(1_040.0), &buffer);
    let measured = log_text_measured(ui, WrapMeasure::Advance(7.42), &buffer);
    assert_eq!(measured, end, "the rows have their height");
    assert_eq!(set_log_level(ui, LevelFilter::Warn), end, "fewer lines");
    assert_eq!(set_log_level(ui, LevelFilter::Warn), [], "the same ones");
    assert_eq!(toggle_errors_only(ui), end, "the errors only");
    assert_eq!(toggle_wrap(ui, &buffer), end, "\"Wrap\" off");
    let logs = &mut ui.detail.as_mut().expect("a detail").logs;
    assert!(logs.following(), "none of these stops it");
    // Somebody who scrolled up reads: a new height moves nothing.
    logs.scrolled_up_at = Some(300);
    assert_eq!(log_area_resized(ui, 500.0), []);
}

/// `1` `2` `3` pick the period of the charts of the CPU and memory once they go back in
/// time, by the physical key too; without a Prometheus they do nothing (M6).
#[test]
fn the_digits_pick_the_period_of_the_charts_with_a_prometheus() {
    use kd_api::OverviewRange;
    let mut ui = detail_ui(detail_pod(), DetailTab::Overview);
    assert!(!press(&mut ui, KeyInput::char("2")).handled);
    assert_eq!(ui.usage_range, OverviewRange::Hour);

    ui.prometheus = Some(fixture::usage_history::prometheus());
    assert!(press(&mut ui, KeyInput::char("3")).handled);
    assert_eq!(ui.usage_range, OverviewRange::Week);
    // AZERTY without Shift.
    let azerty = KeyInput {
        digit: Some(2),
        ..KeyInput::char("é")
    };
    assert!(press(&mut ui, azerty).handled);
    assert_eq!(ui.usage_range, OverviewRange::Day);

    // The other tabs have no charts.
    ui.detail.as_mut().expect("a detail").tab = DetailTab::Events;
    assert!(!press(&mut ui, KeyInput::char("1")).handled);
    assert_eq!(ui.usage_range, OverviewRange::Day);
}

/// `⇧Y` asks for the incident report of the object, from every tab; while a text is typed, it
/// is a letter.
#[test]
fn shift_y_asks_for_the_incident_report_of_the_object() {
    for tab in [DetailTab::Overview, DetailTab::Why, DetailTab::Logs] {
        let mut ui = detail_ui(detail_pod(), tab);
        let outcome = press(&mut ui, KeyInput::char("Y"));
        let report = Effect::OpenIncident(Some(detail_pod()));
        assert_eq!(outcome.effects, [report], "{tab:?}");
    }
    let mut ui = detail_ui(detail_pod(), DetailTab::Logs);
    press(&mut ui, KeyInput::char("/"));
    let outcome = press(&mut ui, KeyInput::char("Y"));
    assert!(outcome.effects.is_empty());
}
