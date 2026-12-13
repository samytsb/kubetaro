//! The shared "Why?" of an Argo CD Application and of a cert-manager Certificate sends
//! nothing beyond the `OpenDetail` it always sent (rule R9 of `docs/behaviour.md`): `w`
//! (or a click on the row) asks for the detail of the object once; moving through the
//! chain (j/k, the arrows, Home/End), unfolding its group, copying it and switching the
//! tabs of the detail send nothing. Enter is "Open <kind> ↵": it opens the cause, as
//! the button does, whatever node has the cursor, and never the detail already shown;
//! a double click on one of its nodes opens nothing. The keyboard order is the one the
//! component draws ([`kd_ui_dioxus::why_chain::focus_order`]).

use kd_api::detail::DetailTab;
use kd_api::resources::{GenericRow, ResourceId, SummaryField};
use kd_api::view::{TableId, TableSnapshot};
use kd_api::{Command, Kind, ObjectKey};
use kd_catalog::Catalog;
use kd_ui_dioxus::chain::{ChainFocus, CopyFormat};
use kd_ui_dioxus::fixture;
use kd_ui_dioxus::keys::{Effect, KeyContext, KeyInput, KeyName, KeyOutcome, handle_key};
use kd_ui_dioxus::state::{Region, Screen, UiState};
use kd_ui_dioxus::why_chain::{
    ArgoInput, CertInput, SIBLINGS_GROUP, WhyChain, WhyState, argo_chain, cert_chain,
    double_click_object, focus_order, node_objects,
};

/// The table of the screen, with the row of `key`.
fn table_of(key: &ObjectKey) -> TableSnapshot<GenericRow> {
    let mut table = TableSnapshot::empty(TableId::Resources);
    table.rows.push_back_mut(GenericRow {
        key: key.clone(),
        cells: Vec::new(),
        uid: None,
        resource_version: None,
        primary_cells: 0,
        created_at: None,
        severity: kd_api::rows::Severity::Failing,
        marks: Default::default(),
        labels: Vec::new(),
        owners: Vec::new(),
        deleted: false,
    });
    table.unfiltered_count = 1;
    table
}

/// The kinds the app knows, as the sidebar names them: every resource of the Argo CD
/// fixture can be opened (a Pod and a Secret too).
fn kind_of(word: &str) -> Option<Kind> {
    match word {
        "Pod" => Some(Kind::Pod),
        "Secret" => Some(Kind::Secret),
        "ConfigMap" => Some(Kind::ConfigMap),
        "Deployment" => Some(Kind::Resource(ResourceId::of("apps", "deployments"))),
        "Service" => Some(Kind::Resource(ResourceId::of("", "services"))),
        "Job" => Some(Kind::Resource(ResourceId::of("batch", "jobs"))),
        _ => None,
    }
}

/// The summary lines of the degraded Application, with a Pod and a Secret among its
/// resources (every node can name an object).
fn argo_fields() -> Vec<SummaryField> {
    let mut fields = fixture::argo_degraded_fields();
    for value in [
        "Pod payments/api-0 · Degraded : Back-off restarting failed container",
        "Secret payments/api-token · OutOfSync",
    ] {
        fields.push(SummaryField {
            label: kd_api::resources::argo::fields::RESOURCE.to_string(),
            value: value.to_string(),
        });
    }
    fields
}

/// The "Why?" the component draws for `key` (an Application with failing resources and
/// two more counted, or a Certificate with a failing Challenge and three pending ones),
/// each with its folded group, `expanded` or not.
fn chain_of(key: &ObjectKey, fields: &[SummaryField], expanded: bool) -> WhyChain {
    let catalog = Catalog::french_utc();
    let state = if key.name == "payments-api" || key.name == "lost-app" {
        argo_chain(
            &catalog,
            ArgoInput {
                key,
                fields: Some(fields),
                row_sync: None,
                row_health: None,
            },
            expanded,
            &kind_of,
            None,
            fixture::NOW,
        )
    } else {
        // Three more Challenges, pending: the last one is folded.
        let mut issuance = fixture::failing_issuance(fixture::NOW);
        for index in 2..5 {
            let mut challenge = issuance.challenges[0].clone();
            challenge.key.name = format!("shop-tls-4-2771503842-{index}");
            challenge.severity = kd_api::rows::Severity::Progressing;
            challenge.state = Some("pending".to_string());
            challenge.reason = None;
            issuance.challenges.push(challenge);
        }
        cert_chain(
            &catalog,
            CertInput {
                key,
                fields: Some(&fixture::certificate_failing_fields()),
                issuance: Some(&issuance),
                row_ready: Some("True"),
                expires: Some(fixture::NOW + 5 * 86_400_000),
                renews: None,
            },
            expanded,
            None,
            fixture::NOW,
        )
    };
    match state {
        WhyState::Shown(chain) => *chain,
        other => panic!("no chain: {other:?}"),
    }
}

/// The chain of `key` from its usual fields.
fn chain_for(key: &ObjectKey, expanded: bool) -> WhyChain {
    chain_of(key, &argo_fields(), expanded)
}

/// One key on `table`, the chain keys moving through `chain`.
fn press(
    ui: &mut UiState,
    table: &TableSnapshot<GenericRow>,
    chain: &WhyChain,
    input: KeyInput,
) -> KeyOutcome {
    let order = focus_order(chain);
    let objects = node_objects(chain);
    handle_key(
        ui,
        &input,
        &KeyContext {
            table,
            picker: &[],
            picker_files: &[],
            chain_focus: &order,
            chain_objects: &objects,
            chain_shown: true,
            logs: Default::default(),
            known_chain: false,
            exec_block: None,
            dialog_open: false,
            current_context: None,
            palette: &[],
            kind_views: &[],
            issues: None,
        },
    )
}

/// The commands an outcome sends.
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

/// The moves through a chain: none of them sends anything.
fn moves() -> Vec<KeyInput> {
    vec![
        KeyInput::char("j"),
        KeyInput::char("j"),
        KeyInput::char("k"),
        KeyInput::plain(KeyName::ArrowDown),
        KeyInput::plain(KeyName::ArrowUp),
        KeyInput::plain(KeyName::End),
        KeyInput::plain(KeyName::Home),
        KeyInput::char("j"),
    ]
}

/// The nodes of `chain`, folded group unfolded (every node the cursor can reach).
fn every_node(chain: &WhyChain) -> Vec<u32> {
    chain.nodes().map(|node| node.id).collect()
}

/// Enter on every node of the chain view (each from the same state): it sends the
/// `OpenDetail` of the cause, "Open <kind> ↵", and nothing else, whatever the node.
fn enter_on_every_node(ui: &UiState, table: &TableSnapshot<GenericRow>, chain: &WhyChain) {
    let target = chain.open.as_ref().expect("Open").target.clone();
    for id in every_node(chain) {
        let mut on_node = ui.clone();
        let key = on_node.why.key.clone().expect("a Why? shown");
        on_node.why.set_cursor(&key, ChainFocus::Node(id));
        let outcome = press(&mut on_node, table, chain, KeyInput::plain(KeyName::Enter));
        assert_eq!(
            sent(&outcome),
            vec![Command::OpenDetail {
                key: target.clone()
            }],
            "Enter on node {id}"
        );
        // A double click opens nothing.
        assert_eq!(double_click_object(chain, id), None, "double click on {id}");
    }
}

#[test]
fn the_why_of_an_application_or_a_certificate_sends_only_its_detail() {
    for (screen, key, cause) in [
        (
            Screen::Argo,
            fixture::argo_app("payments-api"),
            ObjectKey::namespaced(
                Kind::Resource(ResourceId::of("apps", "deployments")),
                "payments",
                "payments-api",
            ),
        ),
        (
            Screen::CertManager,
            fixture::certificate("shop-tls"),
            ObjectKey::namespaced(
                Kind::Resource(kd_api::resources::cert_manager::challenges()),
                "web",
                "shop-tls-4-2771503842-1",
            ),
        ),
    ] {
        let table = table_of(&key);
        let chain = chain_for(&key, false);
        // "Open <kind> ↵" is the cause (a Deployment, a Challenge), and what Enter
        // opens on every node.
        assert_eq!(chain.open.as_ref().map(|open| &open.target), Some(&cause));
        assert!(
            node_objects(&chain)
                .iter()
                .all(|(_, object)| *object == cause),
            "{:?}",
            node_objects(&chain)
        );
        let mut ui = UiState {
            screen,
            ..UiState::default()
        };
        ui.focus = Region::Table;
        // j selects the row: `Select`, as before (its detail is a request to the
        // cluster, never asked by a selection).
        let outcome = press(&mut ui, &table, &chain, KeyInput::char("j"));
        assert_eq!(
            sent(&outcome),
            vec![Command::Select {
                table: TableId::Resources,
                key: Some(key.clone()),
            }]
        );
        // `w`: its "Why?", from its detail, asked for once.
        let outcome = press(&mut ui, &table, &chain, KeyInput::char("w"));
        assert_eq!(
            sent(&outcome),
            vec![Command::OpenDetail { key: key.clone() }]
        );
        assert!(ui.why_visible());
        // In the chain view, every move scrolls its item into view and sends nothing.
        ui.focus = Region::Chain;
        for input in moves() {
            let outcome = press(&mut ui, &table, &chain, input.clone());
            assert!(outcome.handled, "{input:?}");
            assert_eq!(sent(&outcome), Vec::new(), "{input:?}");
            assert!(
                outcome
                    .effects
                    .iter()
                    .all(|effect| matches!(effect, Effect::RevealChainItem(_))),
                "{input:?}"
            );
        }
        assert!(ui.why.cursor_for(&key).is_some(), "the cursor moved");
        // Entering the pane from the keyboard scrolls to that cursor (rule R3).
        let cursor = ui.why.cursor_for(&key).unwrap();
        let mut entered = ui.clone();
        entered.focus = Region::Table;
        let outcome = press(&mut entered, &table, &chain, KeyInput::command_digit(3));
        assert!(
            outcome.effects.contains(&Effect::RevealChainItem(cursor)),
            "{:?}",
            outcome.effects
        );
        // Enter on the folded group unfolds it, in place.
        ui.why.set_cursor(&key, ChainFocus::Group(SIBLINGS_GROUP));
        let outcome = press(&mut ui, &table, &chain, KeyInput::plain(KeyName::Enter));
        assert_eq!(sent(&outcome), Vec::new());
        assert!(ui.why.expanded_for(&key));
        // Enter on any node, the unfolded members included, opens the cause only.
        enter_on_every_node(&ui, &table, &chain_for(&key, true));
        // With the "⋯" menu open, Enter is the menu's: nothing is opened.
        let mut with_menu = ui.clone();
        with_menu.peek.menu = true;
        let outcome = press(
            &mut with_menu,
            &table,
            &chain,
            KeyInput::plain(KeyName::Enter),
        );
        assert!(!outcome.handled && sent(&outcome).is_empty());
        // `y` copies it, from what the app holds.
        let outcome = press(&mut ui, &table, &chain, KeyInput::char("y"));
        assert_eq!(
            outcome.effects,
            vec![Effect::CopyChain(CopyFormat::Markdown)]
        );
        // `s` has no Pod here, even with a Pod node focused: nothing.
        if let Some(pod) = chain.nodes().find(|node| {
            node.object
                .as_ref()
                .is_some_and(|key| key.kind == Kind::Pod)
        }) {
            ui.why.set_cursor(&key, ChainFocus::Node(pod.id));
        }
        let outcome = press(&mut ui, &table, &chain, KeyInput::char("s"));
        assert_eq!(sent(&outcome), Vec::new());
        // Escape goes back to the content, `w` shows the "Why?" again: no second ask.
        let outcome = press(&mut ui, &table, &chain, KeyInput::plain(KeyName::Escape));
        assert_eq!(sent(&outcome), Vec::new());
        let outcome = press(&mut ui, &table, &chain, KeyInput::char("w"));
        assert_eq!(sent(&outcome), Vec::new(), "already asked for");
    }
}

#[test]
fn opening_the_cause_then_coming_back_asks_again_for_the_why() {
    let key = fixture::argo_app("payments-api");
    let table = table_of(&key);
    let chain = chain_for(&key, false);
    let cause = chain.open.as_ref().unwrap().target.clone();
    let mut ui = UiState {
        screen: Screen::Argo,
        ..UiState::default()
    };
    ui.focus = Region::Table;
    press(&mut ui, &table, &chain, KeyInput::char("j"));
    press(&mut ui, &table, &chain, KeyInput::char("w"));
    ui.focus = Region::Chain;
    // ↵: the Deployment, the one detail the app holds now.
    let outcome = press(&mut ui, &table, &chain, KeyInput::plain(KeyName::Enter));
    assert_eq!(sent(&outcome), vec![Command::OpenDetail { key: cause }]);
    // Escape: that detail stops, the "Why?" of the Application under it asks for its
    // own again (it reads it), and shows again.
    let outcome = press(&mut ui, &table, &chain, KeyInput::plain(KeyName::Escape));
    assert_eq!(
        sent(&outcome),
        vec![
            Command::CloseDetail,
            Command::OpenDetail { key: key.clone() }
        ]
    );
    assert!(ui.why_visible());
    assert_eq!(ui.why.key.as_ref(), Some(&key));
    // Opening the Application itself ("Open details" before), then Escape: its detail
    // stops, nothing more is asked, as before.
    let mut own = ui.clone();
    kd_ui_dioxus::keys::open_detail(
        &mut own,
        TableId::Resources,
        key.clone(),
        DetailTab::Overview,
    );
    let outcome = press(&mut own, &table, &chain, KeyInput::plain(KeyName::Escape));
    assert_eq!(sent(&outcome), vec![Command::CloseDetail]);
    // Leaving the view with a detail open: one `CloseDetail`, nothing asked again.
    let mut away = ui.clone();
    kd_ui_dioxus::keys::open_detail(
        &mut away,
        TableId::Resources,
        chain.open.unwrap().target,
        DetailTab::Overview,
    );
    let effects = kd_ui_dioxus::keys::go_to(&mut away, Screen::Pods);
    let commands: Vec<&Command> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Send { command, .. } => Some(command),
            _ => None,
        })
        .collect();
    assert_eq!(
        commands
            .iter()
            .filter(|command| matches!(command, Command::OpenDetail { .. }))
            .count(),
        0,
        "{commands:?}"
    );
    assert_eq!(
        commands
            .iter()
            .filter(|command| matches!(command, Command::CloseDetail))
            .count(),
        1,
        "{commands:?}"
    );
}

#[test]
fn closing_a_detail_asks_again_only_for_a_why_on_screen() {
    // Two Applications: the "Why?" of the first is asked for by a click on its row,
    // then the selection moves to the second (its "Why?" leaves the screen) and Enter
    // opens the second one's detail. Escape closes it: `CloseDetail`, and nothing for
    // the first Application, which nobody looks at any more.
    let first = fixture::argo_app("payments-api");
    let second = fixture::argo_app("checkout-api");
    let mut table = table_of(&first);
    let mut row = table.rows.iter().next().unwrap().clone();
    row.key = second.clone();
    table.rows.push_back_mut(row);
    table.unfiltered_count = 2;
    let chain = chain_for(&first, false);
    let mut ui = UiState {
        screen: Screen::Argo,
        ..UiState::default()
    };
    ui.focus = Region::Table;
    press(&mut ui, &table, &chain, KeyInput::char("j"));
    let effects = kd_ui_dioxus::why::ask_why(&mut ui, first.clone());
    assert_eq!(effects.len(), 1);
    press(&mut ui, &table, &chain, KeyInput::char("j"));
    assert_eq!(ui.peek.key.as_ref(), Some(&second));
    assert!(!ui.why_visible());
    let outcome = press(&mut ui, &table, &chain, KeyInput::plain(KeyName::Enter));
    assert_eq!(
        sent(&outcome),
        vec![Command::OpenDetail {
            key: second.clone()
        }]
    );
    let outcome = press(&mut ui, &table, &chain, KeyInput::plain(KeyName::Escape));
    assert_eq!(sent(&outcome), vec![Command::CloseDetail]);
}

#[test]
fn the_why_tab_of_an_application_or_a_certificate_asks_for_nothing() {
    for (screen, key) in [
        (Screen::Argo, fixture::argo_app("payments-api")),
        (Screen::CertManager, fixture::certificate("shop-tls")),
    ] {
        let table = table_of(&key);
        let chain = chain_for(&key, false);
        let cause = chain.open.as_ref().unwrap().target.clone();
        let mut ui = UiState {
            screen,
            ..UiState::default()
        };
        ui.focus = Region::Table;
        press(&mut ui, &table, &chain, KeyInput::char("j"));
        // Enter opens its detail: `OpenDetail`, as before.
        let outcome = press(&mut ui, &table, &chain, KeyInput::plain(KeyName::Enter));
        assert_eq!(
            sent(&outcome),
            vec![Command::OpenDetail { key: key.clone() }]
        );
        // The arrows pass over the tabs; `w` and a click pick the Why tab: nothing is
        // asked, the tab reads the detail the app holds.
        for input in [
            KeyInput::plain(KeyName::ArrowRight),
            KeyInput::plain(KeyName::ArrowRight),
            KeyInput::plain(KeyName::ArrowLeft),
            KeyInput::char("w"),
        ] {
            let outcome = press(&mut ui, &table, &chain, input.clone());
            assert_eq!(sent(&outcome), Vec::new(), "{input:?}");
        }
        let effects = kd_ui_dioxus::keys::select_tab(&mut ui, TableId::Resources, DetailTab::Why);
        assert!(
            effects
                .iter()
                .all(|effect| !matches!(effect, Effect::Send { .. })),
            "{effects:?}"
        );
        assert_eq!(
            ui.detail.as_ref().map(|detail| detail.tab),
            Some(DetailTab::Why)
        );
        // On the tab, the chain keys move through it and send nothing.
        for input in moves() {
            let outcome = press(&mut ui, &table, &chain, input.clone());
            assert_eq!(sent(&outcome), Vec::new(), "{input:?}");
        }
        assert!(ui.why.cursor_for(&key).is_some(), "the cursor moved");
        // Enter on any node is "Open <kind> ↵": the cause, nothing else.
        for id in every_node(&chain) {
            let mut on_node = ui.clone();
            on_node.why.set_cursor(&key, ChainFocus::Node(id));
            let outcome = press(
                &mut on_node,
                &table,
                &chain,
                KeyInput::plain(KeyName::Enter),
            );
            assert_eq!(
                sent(&outcome),
                vec![Command::OpenDetail { key: cause.clone() }],
                "Enter on node {id}"
            );
        }
        let outcome = press(&mut ui, &table, &chain, KeyInput::char("y"));
        assert_eq!(
            outcome.effects,
            vec![Effect::CopyChain(CopyFormat::Markdown)]
        );
        // Escape closes the detail: `CloseDetail`, as before.
        let outcome = press(&mut ui, &table, &chain, KeyInput::plain(KeyName::Escape));
        assert_eq!(sent(&outcome), vec![Command::CloseDetail]);
    }
}

#[test]
fn the_why_tab_never_opens_the_object_it_is_the_detail_of() {
    // An Application that is its own cause (no resource, no sync, no condition says
    // why): "Open" would open the detail shown.
    let key = ObjectKey::namespaced(
        Kind::Resource(kd_api::resources::argo::applications()),
        "argocd",
        "lost-app",
    );
    let fields = vec![
        SummaryField {
            label: kd_api::resources::argo::fields::SYNC.to_string(),
            value: "Synced".to_string(),
        },
        SummaryField {
            label: kd_api::resources::argo::fields::HEALTH.to_string(),
            value: "Degraded".to_string(),
        },
    ];
    let chain = chain_of(&key, &fields, false);
    assert_eq!(chain.open.as_ref().map(|open| &open.target), Some(&key));
    let table = table_of(&key);
    let mut ui = UiState {
        screen: Screen::Argo,
        ..UiState::default()
    };
    kd_ui_dioxus::keys::open_detail(&mut ui, TableId::Resources, key.clone(), DetailTab::Why);
    for id in every_node(&chain) {
        let mut on_node = ui.clone();
        on_node.why.set_cursor(&key, ChainFocus::Node(id));
        let outcome = press(
            &mut on_node,
            &table,
            &chain,
            KeyInput::plain(KeyName::Enter),
        );
        assert_eq!(sent(&outcome), Vec::new(), "Enter on node {id}");
        assert_eq!(
            on_node.detail.as_ref().map(|detail| detail.tab),
            Some(DetailTab::Why)
        );
    }
}

#[test]
fn y_copies_a_quiet_why_too() {
    let key = fixture::argo_app("payments-api");
    let quiet = chain_of(&key, &fixture::argo_healthy_fields(), false);
    assert!(quiet.quiet.is_some() && focus_order(&quiet).is_empty());
    let table = table_of(&key);
    let mut ui = UiState {
        screen: Screen::Argo,
        ..UiState::default()
    };
    ui.focus = Region::Table;
    press(&mut ui, &table, &quiet, KeyInput::char("j"));
    press(&mut ui, &table, &quiet, KeyInput::char("w"));
    ui.focus = Region::Chain;
    let outcome = press(&mut ui, &table, &quiet, KeyInput::char("y"));
    assert_eq!(
        outcome.effects,
        vec![Effect::CopyChain(CopyFormat::Markdown)]
    );
    // In the Why tab of its detail too.
    kd_ui_dioxus::keys::open_detail(&mut ui, TableId::Resources, key, DetailTab::Why);
    let outcome = press(&mut ui, &table, &quiet, KeyInput::char("y"));
    assert_eq!(
        outcome.effects,
        vec![Effect::CopyChain(CopyFormat::Markdown)]
    );
}
