//! Cordon, drain, trigger and suspend on screen, rendered headless with dioxus-ssr in
//! French:
//! - a Node shows "Cordonner…" (or "Décordonner…" once cordoned) and "Drainer…" before
//!   "Éditer" on the bar of its drawer and in the menu of its row; a CronJob shows
//!   "Déclencher…" and "Suspendre…" (or "Reprendre…" once suspended); offline, the
//!   cordon is disabled with the reason of the bar, the drain is not (kubectl talks to
//!   the cluster);
//! - the popups: a cordon names the Node and what it does, a trigger names the Job it
//!   creates, a suspend recalls Argo CD, a drain shows the command its terminal runs
//!   in the danger style, with no namespace line;
//! - the toasts of their answers.

use dioxus::prelude::*;
use kd_api::codes::param;
use kd_api::connection::ConnectionState;
use kd_api::detail::{DetailSummary, DetailTab};
use kd_api::protected::{ProtectedAction, WriteNote};
use kd_api::resources::{
    CellValue, ColumnDef, ColumnType, GenericRow, KindCategory, KindList, KindView, RelatedObject,
    RelationKind, ResourceId, ResourceKind, SummaryField,
};
use kd_api::rows::Severity;
use kd_api::view::TableId;
use kd_api::{Code, Event, Kind, ObjectKey, Params};
use kd_catalog::{Catalog, keys};
use kd_ui_dioxus::fixture::{NOW, detail_ui, resource_detail};
use kd_ui_dioxus::protected::fixture::{
    CONTEXT, NODE_CRON_UID, TRIGGERED_JOB, cron_job, drain_confirmation, live_fixture, node,
    popup_open, write_confirmation,
};
use kd_ui_dioxus::row_menu::RowMenu;
use kd_ui_dioxus::source::{Fixture, Source};
use kd_ui_dioxus::state::{Screen, UiState};
use kd_ui_dioxus::ui::{App, AppContext};

fn catalog() -> Catalog {
    Catalog::french_utc()
}

fn render(fixture: Fixture, ui: UiState) -> String {
    let context = AppContext {
        source: Source::fixture(fixture),
        catalog: catalog(),
        preferences: None,
        initial: ui,
        downloads: None,
    };
    let mut dom = VirtualDom::new(App).with_root_context(context);
    dom.rebuild_in_place();
    dioxus_ssr::render(&dom)
}

/// `text` as the renderer escapes it in a text node.
fn esc(text: &str) -> String {
    text.replace('&', "&#38;")
        .replace('<', "&#60;")
        .replace('>', "&#62;")
        .replace('\'', "&#39;")
        .replace('"', "&#34;")
}

/// Asserts that `parts` come in this order in `text`.
fn in_order(text: &str, parts: &[&str]) {
    let mut last = 0;
    for part in parts {
        let at = text[last..]
            .find(part)
            .unwrap_or_else(|| panic!("{part} missing or out of order"));
        last += at + part.len();
    }
}

/// The `<button …>` tag around the first button whose text contains `label`.
fn button_tag<'a>(html: &'a str, label: &str) -> &'a str {
    let at = html
        .find(label)
        .unwrap_or_else(|| panic!("no {label:?} in the page"));
    let start = html[..at].rfind("<button").expect("a button");
    &html[start..at]
}

fn kind(id: ResourceId, name: &str, group: &str, plural: &str, namespaced: bool) -> ResourceKind {
    ResourceKind {
        id,
        kind: Kind::Resource(id),
        name: name.to_string(),
        group: group.to_string(),
        version: "v1".to_string(),
        plural: plural.to_string(),
        namespaced,
        can_list: true,
        can_watch: true,
        category: KindCategory::Workloads,
        dedicated_page: false,
    }
}

/// The live fixture of the list of `key` (one row, the cell `column` = `cell`) with the
/// detail of `key` (`fields`).
fn fixture_of(key: ObjectKey, fields: Vec<SummaryField>, column: &str, cell: CellValue) -> Fixture {
    let Kind::Resource(id) = key.kind else {
        panic!("a resource");
    };
    let mut fixture = live_fixture(resource_detail(key.clone(), fields, None));
    fixture.kinds = std::sync::Arc::new(KindList {
        kinds: vec![
            ResourceKind {
                category: KindCategory::Cluster,
                ..kind(ResourceId::of("", "nodes"), "Node", "", "nodes", false)
            },
            kind(
                ResourceId::of("batch", "cronjobs"),
                "CronJob",
                "batch",
                "cronjobs",
                true,
            ),
        ],
        ..KindList::default()
    });
    let mut view = KindView::closed();
    view.kind = Some(id);
    view.columns = ["Name", column]
        .into_iter()
        .map(|name| ColumnDef {
            name: name.to_string(),
            column_type: ColumnType::String,
            format: String::new(),
            priority: 0,
        })
        .collect();
    view.primary_columns = 2;
    view.table.rows.push_back_mut(GenericRow {
        key: key.clone(),
        uid: None,
        resource_version: None,
        cells: vec![CellValue::Text(key.name.clone()), cell],
        primary_cells: 2,
        created_at: None,
        deleting_at: None,
        severity: Severity::Healthy,
        marks: Default::default(),
        labels: Vec::new(),
        owners: Vec::new(),
        volume: None,
        meters: Default::default(),
        deleted: false,
    });
    view.table.unfiltered_count = 1;
    fixture.kind_view = std::sync::Arc::new(view);
    fixture
}

fn field(label: &str, value: &str) -> SummaryField {
    SummaryField {
        label: label.to_string(),
        value: value.to_string(),
    }
}

/// A Node: cordoned or not, in its detail and its row.
fn node_fixture(cordoned: bool) -> Fixture {
    let mut fields = vec![field("kinds.field.node_status", "Ready")];
    let status = if cordoned {
        fields[0].value = "Ready,SchedulingDisabled".to_string();
        fields.push(field("kinds.field.node_cordoned", "SchedulingDisabled"));
        "Ready,SchedulingDisabled"
    } else {
        "Ready"
    };
    fixture_of(
        node(),
        fields,
        "Status",
        CellValue::Text(status.to_string()),
    )
}

/// A CronJob: suspended or not, in its detail and its row.
fn cron_fixture(suspended: bool) -> Fixture {
    fixture_of(
        cron_job(),
        vec![field("kinds.field.suspend", &suspended.to_string())],
        "Suspend",
        CellValue::Bool(suspended),
    )
}

/// The list of `key` with its drawer over it.
fn ui_of(key: ObjectKey) -> UiState {
    let Kind::Resource(id) = key.kind else {
        panic!("a resource");
    };
    let mut ui = detail_ui(key.clone(), DetailTab::Overview);
    ui.show_screen(Screen::Kind(id));
    ui.detail = detail_ui(key, DetailTab::Overview).detail;
    ui
}

/// The menu of the row of `key`, the drawer closed.
fn menu_of(key: ObjectKey) -> UiState {
    let mut ui = ui_of(key.clone());
    ui.detail = None;
    ui.row_menu = Some(RowMenu::new(key, TableId::Resources));
    ui
}

#[test]
fn a_node_offers_the_cordon_or_the_uncordon_that_applies_then_the_drain() {
    let html = render(node_fixture(false), ui_of(node()));
    let bar = &html[html.find("Cordonner…").expect("the bar")..];
    in_order(bar, &["Drainer…", "Éditer", "Supprimer…"]);
    assert!(!html.contains("Décordonner…"));
    for label in ["Cordonner…", "Drainer…"] {
        let tag = button_tag(&html, label);
        assert!(!tag.contains("disabled"), "{label}: {tag}");
    }
    // Cordoned: "Décordonner…" instead, on the bar and in the menu of its row.
    let html = render(node_fixture(true), ui_of(node()));
    assert!(html.contains("Décordonner…"));
    assert!(!html.contains(">Cordonner…"));
    let html = render(node_fixture(true), menu_of(node()));
    let at = html.find("role=\"menu\"").expect("the menu of the row");
    in_order(
        &html[at..],
        &[
            "<span>Décordonner…</span>",
            "<span>Drainer…</span>",
            "<span>Éditer</span>",
            "<span>Copier le nom</span>",
            "<span>Supprimer…</span>",
        ],
    );
    let html = render(node_fixture(false), menu_of(node()));
    assert!(html.contains("<span>Cordonner…</span>"));

    // Offline: the cordon is disabled with the reason of the bar; the drain is not
    // (kubectl talks to the cluster, like a shell).
    let mut fixture = node_fixture(false);
    fixture.status.connection.state = ConnectionState::Offline;
    let html = render(fixture, ui_of(node()));
    let params = Params::from([(param::CONTEXT.to_string(), CONTEXT.to_string())]);
    let reason = esc(&catalog().message(Code::ProtectedOffline, &params, NOW));
    let tag = button_tag(&html, "Cordonner…");
    assert!(tag.contains("aria-disabled=\"true\""), "{tag}");
    assert!(
        tag.contains("aria-describedby=\"detail-cordon-reason\""),
        "{tag}"
    );
    assert!(html.contains(&format!(
        "<span id=\"detail-cordon-reason\" class=\"protected-reason vh\">{reason}</span>"
    )));
    let tag = button_tag(&html, "Drainer…");
    assert!(!tag.contains("disabled"), "{tag}");
}

/// The Pods to look at first are links, as in "Liés" beside them (D5): the keyboard reaches them.
#[test]
fn the_pods_to_look_at_first_are_links() {
    let mut fixture = node_fixture(false);
    let detail = fixture.data.detail.as_mut().expect("the detail");
    let DetailSummary::Resource(summary) = &mut detail.summary else {
        panic!("a resource");
    };
    let pod = |label: &str, name: &str, known: bool| RelatedObject {
        relation: RelationKind::Child,
        label: Some(label.to_string()),
        kind_name: "Pod".to_string(),
        namespace: Some("kd-it-app".to_string()),
        name: name.to_string(),
        key: known.then(|| ObjectKey::namespaced(Kind::Pod, "kd-it-app", name)),
    };
    summary.relations = vec![
        pod("kinds.relation.node_pod_failing", "api-s1", true),
        pod("kinds.relation.node_pod_warning", "api-s2", false),
    ];
    let html = render(fixture, ui_of(node()));
    let part = &html[html.find("node-pods").expect("the Pods of the Node")..];
    let part = &part[..part.find("</section>").expect("its end")];
    let at = part.find(">kd-it-app/api-s1<").expect("the Pod");
    let tag = &part[part[..at].rfind('<').expect("its tag")..at];
    assert!(tag.starts_with("<a class=\"rlink\""), "{tag}");
    assert!(tag.contains("title=\"Ouvrir Pod kd-it-app/api-s1"), "{tag}");
    assert!(part.contains(">Pod en échec<"), "{part}");
    let at = part.find(">kd-it-app/api-s2<").expect("the other");
    let tag = &part[part[..at].rfind('<').expect("its tag")..at];
    assert!(tag.starts_with("<span class=\"rname\""), "{tag}");
}

#[test]
fn a_cron_job_offers_the_trigger_then_the_suspend_or_the_resume_that_applies() {
    let html = render(cron_fixture(false), ui_of(cron_job()));
    let bar = &html[html.find("Déclencher…").expect("the bar")..];
    in_order(bar, &["Suspendre…", "Éditer", "Supprimer…"]);
    assert!(!html.contains("Reprendre…"));
    let html = render(cron_fixture(true), ui_of(cron_job()));
    in_order(&html, &["Déclencher…", "Reprendre…", "Éditer"]);
    assert!(!html.contains("Suspendre…"));
    // The menu of the row reads the row: `Suspend` true.
    let html = render(cron_fixture(true), menu_of(cron_job()));
    let at = html.find("role=\"menu\"").expect("the menu of the row");
    in_order(
        &html[at..],
        &[
            "<span>Déclencher…</span>",
            "<span>Reprendre…</span>",
            "<span>Éditer</span>",
            "<span>Supprimer…</span>",
        ],
    );
}

#[test]
fn the_popup_of_a_cordon_names_the_node_and_what_it_does() {
    let mut fixture = node_fixture(false);
    let cordon = ProtectedAction::Cordon {
        object: node(),
        unschedulable: true,
    };
    fixture.data.protected.confirmation =
        Some(Box::new(write_confirmation(11, cordon, "Node", Vec::new())));
    let html = render(fixture, popup_open(ui_of(node()), 11));
    let popup = &html[html.find("protected-confirm").expect("the popup")..];
    let catalog = catalog();
    let line = catalog.text_with(
        keys::CONFIRM_CORDON_OBJECT,
        &[("kind", "Node"), ("name", "worker-1")],
    );
    assert_eq!(line, "Cordonner Node worker-1");
    assert!(
        popup.contains(&format!(">{}<", esc(&line))),
        "the action line"
    );
    assert!(popup.contains(&format!("<code>{NODE_CRON_UID}</code>")));
    assert!(
        !popup.contains("<dt>Namespace</dt>"),
        "a Node has no namespace"
    );
    let effect = catalog.text(keys::CORDON_EFFECT);
    assert!(popup.contains(&esc(&effect)));
    let submit = button_tag(popup, ">Cordonner</button>");
    assert!(submit.contains("class=\"btn primary"), "{submit}");
}

#[test]
fn the_popup_of_a_trigger_names_the_job_it_creates() {
    let mut fixture = cron_fixture(false);
    let trigger = ProtectedAction::Trigger { object: cron_job() };
    fixture.data.protected.confirmation = Some(Box::new(write_confirmation(
        12,
        trigger,
        "CronJob",
        Vec::new(),
    )));
    let html = render(fixture, popup_open(ui_of(cron_job()), 12));
    let popup = &html[html.find("protected-confirm").expect("the popup")..];
    let catalog = catalog();
    let line = catalog.text_with(
        keys::CONFIRM_TRIGGER_OBJECT,
        &[("kind", "CronJob"), ("name", "backup")],
    );
    assert!(
        popup.contains(&format!(">{}<", esc(&line))),
        "the action line"
    );
    in_order(
        popup,
        &[
            "<dt>Nouveau Job</dt>",
            &format!("<code>{TRIGGERED_JOB}</code>"),
        ],
    );
    assert!(popup.contains(&esc(&catalog.text(keys::TRIGGER_EFFECT))));
    let submit = button_tag(popup, ">Créer le Job</button>");
    assert!(submit.contains("class=\"btn primary"), "{submit}");
}

#[test]
fn the_popup_of_a_suspend_recalls_argo_cd() {
    let mut fixture = cron_fixture(false);
    let suspend = ProtectedAction::Suspend {
        object: cron_job(),
        suspend: true,
    };
    let notes = vec![WriteNote::ArgoCd {
        application: Some("ops".to_string()),
    }];
    fixture.data.protected.confirmation =
        Some(Box::new(write_confirmation(13, suspend, "CronJob", notes)));
    let html = render(fixture, popup_open(ui_of(cron_job()), 13));
    let popup = &html[html.find("protected-confirm").expect("the popup")..];
    let catalog = catalog();
    let effect = catalog.text(keys::SUSPEND_EFFECT);
    let argo = catalog.text_with(keys::SCALE_NOTE_ARGO_APP, &[("application", "ops")]);
    in_order(
        popup,
        &[&esc(&effect), "class=\"write-notes\"", &esc(&argo)],
    );
    assert!(!popup.contains("Nouveau Job"));
    let submit = button_tag(popup, ">Suspendre</button>");
    assert!(submit.contains("class=\"btn primary"), "{submit}");
}

#[test]
fn the_popup_of_a_drain_shows_the_command_of_its_terminal() {
    let mut fixture = node_fixture(false);
    fixture.data.protected.confirmation = Some(Box::new(drain_confirmation(14)));
    let html = render(fixture, popup_open(ui_of(node()), 14));
    let popup = &html[html.find("protected-confirm").expect("the popup")..];
    let catalog = catalog();
    let line = catalog.text_with(
        keys::CONFIRM_DRAIN_OBJECT,
        &[("kind", "Node"), ("name", "worker-1")],
    );
    assert!(
        popup.contains(&format!(">{}<", esc(&line))),
        "the action line"
    );
    assert!(
        !popup.contains("<dt>Namespace</dt>"),
        "a Node has no namespace"
    );
    in_order(
        popup,
        &[
            "<dt>Commande</dt>",
            "kubectl drain worker-1 --ignore-daemonsets --delete-emptydir-data",
        ],
    );
    assert!(popup.contains(&esc(&catalog.text(keys::DRAIN_EFFECT))));
    let submit = button_tag(popup, ">Drainer dans un terminal</button>");
    assert!(submit.contains("class=\"btn danger"), "{submit}");
}

#[test]
fn the_answers_of_a_cordon_a_trigger_and_a_drain_are_toasts() {
    let catalog = catalog();
    let mut fixture = node_fixture(false);
    fixture.data.protected.apply(Event::WriteApplied {
        action: ProtectedAction::Cordon {
            object: node(),
            unschedulable: false,
        },
        kind_name: "Node".to_string(),
        job: None,
    });
    let html = render(fixture, ui_of(node()));
    let uncordoned = catalog.text_with(
        keys::UNCORDON_APPLIED,
        &[("kind", "Node"), ("name", "worker-1")],
    );
    assert!(html.contains(&format!(
        "<div class=\"toast on-slab\" role=\"status\">{}</div>",
        esc(&uncordoned)
    )));

    let mut fixture = cron_fixture(false);
    fixture.data.protected.apply(Event::WriteApplied {
        action: ProtectedAction::Trigger { object: cron_job() },
        kind_name: "CronJob".to_string(),
        job: Some(TRIGGERED_JOB.to_string()),
    });
    let html = render(fixture, ui_of(cron_job()));
    let triggered = catalog.text_with(
        keys::TRIGGER_APPLIED,
        &[
            ("job", TRIGGERED_JOB),
            ("kind", "CronJob"),
            ("name", "backup"),
        ],
    );
    assert_eq!(
        triggered,
        format!("Job {TRIGGERED_JOB} créé depuis CronJob backup")
    );
    assert!(html.contains(&esc(&triggered)));

    let mut fixture = node_fixture(false);
    fixture.data.protected.apply(Event::ExecLaunched {
        pod: node(),
        container: String::new(),
        terminal: "Terminal".to_string(),
    });
    let html = render(fixture, ui_of(node()));
    let launched = catalog.text_with(keys::DRAIN_LAUNCHED, &[("terminal", "Terminal")]);
    assert_eq!(launched, "Drainage ouvert dans Terminal");
    assert!(html.contains(&esc(&launched)));
}
