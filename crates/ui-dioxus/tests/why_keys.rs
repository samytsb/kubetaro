//! The shared "Why?" of an Argo CD Application and of a cert-manager Certificate, in
//! the Why tab of their detail, sends nothing beyond the `OpenDetail` it always sent
//! (rule R9 of `docs/behaviour.md`): moving through the chain (j/k, the arrows,
//! Home/End), unfolding its group, copying it and switching the tabs of the detail send
//! nothing. Enter is "Open <kind> ↵": it opens the cause, as the button does, whatever
//! node has the cursor, and never the detail already shown; a double click on one of
//! its nodes opens nothing. The keyboard order is the one the component draws
//! ([`kd_ui_dioxus::why_chain::focus_order`]).

use kd_api::application::{ApplicationDepth, DeployedResource};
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
    ArgoInput, CertInput, SIBLINGS_GROUP, WhyChain, WhyState, WhyStep, argo_chain, cert_chain,
    double_click_object, focus_order, node_objects, parse_resource, steps,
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
        deleting_at: None,
        severity: kd_api::rows::Severity::Failing,
        marks: Default::default(),
        labels: Vec::new(),
        owners: Vec::new(),
        volume: None,
        meters: Default::default(),
        deleted: false,
    });
    table.unfiltered_count = 1;
    table
}

/// The kinds the cluster serves: every resource of the Argo CD fixture can be opened (a Pod
/// and a Secret too).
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

/// What the host says of the resources of `fields`: each has its key.
fn deployed(fields: &[SummaryField]) -> ApplicationDepth {
    let resources = (fields.iter())
        .filter(|line| line.label == kd_api::resources::argo::fields::RESOURCE)
        .filter_map(|line| parse_resource(&line.value))
        .map(|found| DeployedResource {
            key: kind_of(&found.kind).map(|kind| ObjectKey {
                kind,
                namespace: found.namespace.clone(),
                name: found.name.clone(),
            }),
            kind: found.kind,
            namespace: found.namespace,
            name: found.name,
            ..DeployedResource::default()
        })
        .collect();
    ApplicationDepth {
        resources,
        ..ApplicationDepth::default()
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
                depth: Some(&deployed(fields)),
                row_sync: None,
                row_health: None,
            },
            expanded,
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
            chain_steps: &steps(&chain.lines)
                .iter()
                .map(WhyStep::stops)
                .collect::<Vec<_>>(),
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

#[test]
fn the_why_tab_of_an_application_or_a_certificate_asks_for_nothing() {
    for (key, cause) in [
        (
            fixture::argo_app("payments-api"),
            ObjectKey::namespaced(
                Kind::Resource(ResourceId::of("apps", "deployments")),
                "payments",
                "payments-api",
            ),
        ),
        (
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
        let Kind::Resource(id) = key.kind else {
            panic!("a kind of the generic browser");
        };
        let mut ui = UiState {
            screen: Screen::Kind(id),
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
        // Until the render noted that it fails, it has no Why tab: `w` does nothing.
        let outcome = press(&mut ui, &table, &chain, KeyInput::char("w"));
        assert_eq!(sent(&outcome), Vec::new());
        assert_eq!(
            ui.detail.as_ref().map(|detail| detail.tab),
            Some(DetailTab::Overview)
        );
        // Its "Why?" has a cause (degraded, a failing Challenge): the render notes it
        // (`ui::detail::note_failing`), and the Why tab shows.
        ui.detail.as_mut().expect("the detail").failing = true;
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
        // Enter on the folded group unfolds it, in place.
        ui.why.set_cursor(&key, ChainFocus::Group(SIBLINGS_GROUP));
        let outcome = press(&mut ui, &table, &chain, KeyInput::plain(KeyName::Enter));
        assert_eq!(sent(&outcome), Vec::new());
        assert!(ui.why.expanded_for(&key));
        // Enter on any node, the unfolded members included, is "Open <kind> ↵": the
        // cause, nothing else; a double click opens nothing.
        let expanded = chain_for(&key, true);
        for id in every_node(&expanded) {
            let mut on_node = ui.clone();
            on_node.why.set_cursor(&key, ChainFocus::Node(id));
            let outcome = press(
                &mut on_node,
                &table,
                &expanded,
                KeyInput::plain(KeyName::Enter),
            );
            assert_eq!(
                sent(&outcome),
                vec![Command::OpenDetail { key: cause.clone() }],
                "Enter on node {id}"
            );
            assert_eq!(
                double_click_object(&expanded, id),
                None,
                "double click on {id}"
            );
        }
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
        screen: Screen::Kind(kd_api::resources::argo::applications()),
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
        screen: Screen::Kind(kd_api::resources::argo::applications()),
        ..UiState::default()
    };
    // In the Why tab of its detail.
    kd_ui_dioxus::keys::open_detail(&mut ui, TableId::Resources, key, DetailTab::Why);
    let outcome = press(&mut ui, &table, &quiet, KeyInput::char("y"));
    assert_eq!(
        outcome.effects,
        vec![Effect::CopyChain(CopyFormat::Markdown)]
    );
}

#[test]
fn left_and_right_go_along_a_chain_and_past_its_ends_to_the_tabs() {
    let key = fixture::argo_app("payments-api");
    let chain = chain_for(&key, false);
    let table = table_of(&key);
    let stops: Vec<Vec<ChainFocus>> = steps(&chain.lines).iter().map(WhyStep::stops).collect();
    let [resources, sync, application] = stops.as_slice() else {
        panic!("three steps: {stops:?}");
    };
    assert!(resources.len() > 1, "the resources share one step");
    let mut ui = fixture::detail_ui(key.clone(), DetailTab::Why);
    ui.screen = Screen::Kind(kd_api::resources::argo::applications());
    ui.focus = Region::Detail;
    if let Some(detail) = ui.detail.as_mut() {
        detail.failing = true;
    }
    let go = |ui: &mut UiState, name: KeyName| {
        let outcome = press(ui, &table, &chain, KeyInput::plain(name));
        assert_eq!(sent(&outcome), Vec::new());
        (
            ui.why.cursor_for(&key),
            ui.detail.as_ref().map(|detail| detail.tab),
        )
    };
    let why = Some(DetailTab::Why);
    // The cursor starts on the Application, the last step.
    assert_eq!(go(&mut ui, KeyName::ArrowLeft), (Some(sync[0]), why));
    assert_eq!(go(&mut ui, KeyName::ArrowLeft), (Some(resources[0]), why));
    // From any stop of a step, → goes to the next step.
    assert_eq!(go(&mut ui, KeyName::ArrowDown), (Some(resources[1]), why));
    assert_eq!(go(&mut ui, KeyName::ArrowRight), (Some(sync[0]), why));
    assert_eq!(
        go(&mut ui, KeyName::ArrowRight),
        (Some(application[0]), why)
    );
    // Past the last step, the tab beside; back on the tab, the cursor is where it was.
    let (cursor, tab) = go(&mut ui, KeyName::ArrowRight);
    assert_eq!(cursor, Some(application[0]));
    assert_eq!(tab, Some(DetailTab::Resources));
    assert_eq!(go(&mut ui, KeyName::ArrowLeft), (Some(application[0]), why));
}
