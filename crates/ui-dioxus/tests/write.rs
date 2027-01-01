//! Scale and restart on screen, rendered headless with dioxus-ssr in French:
//! - a Deployment shows "Mettre à l'échelle…" and "Redémarrer…" before "Éditer" on the
//!   bar of its drawer and in the menu of its row, "Supprimer…" last; offline, both are
//!   disabled with the reason of the bar;
//! - the scale dialog: the field prefilled with the replicas held, the bounds, Enter or
//!   "Continuer…" only while the count is valid, Escape closes; it sends nothing to the
//!   cluster (it asks the host for its popup);
//! - the popup of a scale ("Réplicas 3 → 5", the notes the app holds) and of a restart;
//! - the toasts and the banner of their answers.

use dioxus::prelude::*;
use kd_api::Code;
use kd_api::codes::param;
use kd_api::connection::ConnectionState;
use kd_api::detail::DetailTab;
use kd_api::edit::EditCause;
use kd_api::protected::{ProtectedAction, WriteNote};
use kd_api::resources::{
    CellValue, ColumnDef, ColumnType, GenericRow, KindCategory, KindList, KindView, ResourceId,
    ResourceKind, SummaryField,
};
use kd_api::rows::Severity;
use kd_api::view::TableId;
use kd_api::{Event, Kind, Params};
use kd_catalog::{Catalog, keys};
use kd_ui_dioxus::fixture::{NOW, detail_ui, resource_detail};
use kd_ui_dioxus::protected::fixture::{
    CONTEXT, WRITE_UID, deployment, live_fixture, popup_open, restart_confirmation,
    scale_confirmation,
};
use kd_ui_dioxus::protected::{ExecBanner, ProtectedNotice, ScaleDialog};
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

fn deployments() -> ResourceId {
    ResourceId::of("apps", "deployments")
}

/// The live fixture of the Deployments list (the row of `payments/api`, "2/3" ready)
/// with the detail of `payments/api` (3 replicas).
fn deployment_fixture() -> Fixture {
    let id = deployments();
    let mut fixture = live_fixture(resource_detail(
        deployment(),
        vec![SummaryField {
            label: "kinds.field.desired".to_string(),
            value: "3".to_string(),
        }],
        None,
    ));
    fixture.kinds = std::sync::Arc::new(KindList {
        kinds: vec![ResourceKind {
            id,
            kind: Kind::Resource(id),
            name: "Deployment".to_string(),
            group: "apps".to_string(),
            version: "v1".to_string(),
            plural: "deployments".to_string(),
            namespaced: true,
            can_list: true,
            can_watch: true,
            category: KindCategory::Workloads,
            dedicated_page: false,
        }],
        ..KindList::default()
    });
    let mut view = KindView::closed();
    view.kind = Some(id);
    view.columns = ["Name", "Ready"]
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
        key: deployment(),
        uid: None,
        resource_version: None,
        cells: vec![
            CellValue::Text("api".to_string()),
            CellValue::Text("2/3".to_string()),
        ],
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

/// The Deployments list with the drawer of `payments/api` over it.
fn deployment_ui() -> UiState {
    let mut ui = detail_ui(deployment(), DetailTab::Overview);
    ui.show_screen(Screen::Kind(deployments()));
    ui.detail = detail_ui(deployment(), DetailTab::Overview).detail;
    ui
}

#[test]
fn a_deployment_offers_scale_and_restart_before_edit_and_delete() {
    let scale = esc("Mettre à l'échelle…");
    let html = render(deployment_fixture(), deployment_ui());
    let bar = &html[html.find(&scale).expect("the bar")..];
    in_order(bar, &["Redémarrer…", "Éditer", "Supprimer…"]);
    for label in [scale.as_str(), "Redémarrer…"] {
        let tag = button_tag(&html, label);
        assert!(!tag.contains("disabled"), "{label}: {tag}");
    }
    // The menu of its row: the same items, the copy, then "Supprimer…" last.
    let mut ui = deployment_ui();
    ui.detail = None;
    ui.row_menu = Some(RowMenu::new(deployment(), TableId::Resources));
    let html = render(deployment_fixture(), ui);
    let at = html.find("role=\"menu\"").expect("the menu of the row");
    in_order(
        &html[at..],
        &[
            &format!("<span>{scale}</span>"),
            "<span>Redémarrer…</span>",
            "<span>Éditer</span>",
            "<span>Copier le nom</span>",
            "<span>Supprimer…</span>",
        ],
    );

    // Offline: both disabled, with the reason of the bar (its tooltip and the
    // accessible description of the button).
    let mut fixture = deployment_fixture();
    fixture.status.connection.state = ConnectionState::Offline;
    let html = render(fixture, deployment_ui());
    let params = Params::from([(param::CONTEXT.to_string(), CONTEXT.to_string())]);
    let reason = esc(&catalog().message(Code::ProtectedOffline, &params, NOW));
    for (label, id) in [
        (scale.as_str(), "detail-scale-reason"),
        ("Redémarrer…", "detail-restart-reason"),
    ] {
        let tag = button_tag(&html, label);
        assert!(tag.contains("aria-disabled=\"true\""), "{label}: {tag}");
        assert!(tag.contains(&format!("aria-describedby=\"{id}\"")), "{tag}");
        assert!(html.contains(&format!(
            "<span id=\"{id}\" class=\"protected-reason vh\">{reason}</span>"
        )));
    }
}

/// The actions a small window has no room for go into the "⋯" of the detail, with their key
/// and their reason: those of the kind from the right, then "Éditer", then "Supprimer…".
#[test]
fn the_actions_that_do_not_fit_go_into_the_menu_of_the_detail() {
    let page = |width: f64, state: ConnectionState| {
        let mut key = deployment();
        key.name = "checkout-orders-consumer-europe".to_string();
        let mut fixture = deployment_fixture();
        fixture.status.connection.state = state;
        fixture.data.detail.as_mut().expect("a detail").key = key.clone();
        let mut ui = deployment_ui();
        ui.detail.as_mut().expect("a detail").key = key;
        ui.window.width = width;
        ui.fold = kd_ui_dioxus::frame::SidebarFold::Open;
        ui.detail.as_mut().expect("a detail").menu = true;
        let html = render(fixture, ui);
        let top = &html[html.find("class=\"dtop\"").expect("the top")..];
        let top = &top[..top.find("class=\"utabs\"").expect("the tabs")];
        let (line, menu) = top.split_once("class=\"pmenu on-slab\"").expect("the menu");
        (line.to_string(), menu.to_string())
    };
    let scale = esc("Mettre à l'échelle…");
    let (line, menu) = page(1440.0, ConnectionState::Connected);
    in_order(&line, &[&scale, "Redémarrer…", "Éditer", "Supprimer…"]);
    in_order(
        &menu,
        &["Revenir en arrière…", "pmenu-sep", "Copier le nom"],
    );
    assert!(!menu.contains("Éditer") && !menu.contains("Supprimer…"));

    let (line, menu) = page(1100.0, ConnectionState::Connected);
    in_order(&line, &["Logs", "Éditer", "Supprimer…"]);
    in_order(
        &menu,
        &[
            "Redirection de port…<span class=\"kbd\">⇧F</span>",
            &scale,
            "Redémarrer…",
            "Revenir en arrière…",
            "pmenu-sep",
            "Copier le nom",
        ],
    );
    assert!(!menu.contains("Éditer") && !menu.contains("Supprimer…"));

    // Offline, an action of the menu keeps its reason.
    let (_, menu) = page(1100.0, ConnectionState::Offline);
    let tag = button_tag(&menu, "Redémarrer…");
    assert!(tag.contains("aria-disabled=\"true\""), "{tag}");
    assert!(
        tag.contains("aria-describedby=\"detail-restart-reason\""),
        "{tag}"
    );
}

#[test]
fn the_scale_dialog_starts_from_the_replicas_held_and_continues_only_with_a_valid_count() {
    let mut ui = deployment_ui();
    ui.protected.scale = Some(ScaleDialog {
        object: deployment(),
        value: "3".to_string(),
        current: Some(3),
        typed: false,
    });
    let html = render(deployment_fixture(), ui.clone());
    let dialog = &html[html
        .find("protected-confirm port-forward scale")
        .expect("the dialog")..];
    let catalog = catalog();
    let title = catalog.text_with(
        keys::CONFIRM_SCALE_OBJECT,
        &[("kind", "Deployment"), ("name", "api")],
    );
    assert!(
        dialog.contains(&format!("<h2>{}</h2>", esc(&title))),
        "the title"
    );
    assert!(dialog.contains(&format!("<code>{CONTEXT}</code>")));
    assert!(dialog.contains("<code>payments</code>"));
    assert!(dialog.contains("inputmode=\"numeric\""));
    assert!(dialog.contains("value=\"3\""), "prefilled");
    let current = catalog.text_with(keys::SCALE_CURRENT, &[("replicas", "3")]);
    let bounds = catalog.text_with(keys::SCALE_BOUNDS, &[("max", "1000")]);
    assert!(dialog.contains(&format!("{} · {}", esc(&current), esc(&bounds))));
    let next = button_tag(dialog, "Continuer…");
    assert!(next.contains("class=\"btn primary\""), "{next}");
    assert!(!next.contains("disabled"), "{next}");
    assert!(
        html.contains("inert=\"true\""),
        "the window under it is inert"
    );
    // Out of bounds: "Continuer…" disabled.
    for value in ["1001", "", "-1"] {
        let mut ui = ui.clone();
        if let Some(dialog) = ui.protected.scale.as_mut() {
            dialog.value = value.to_string();
            dialog.typed = true;
        }
        let html = render(deployment_fixture(), ui);
        let next = button_tag(&html, "Continuer…");
        assert!(next.contains("disabled"), "{value:?}: {next}");
    }
    assert_eq!(catalog.text(keys::SCALE_CONTINUE), "Continuer…");
}

#[test]
fn the_popup_of_a_scale_shows_the_replicas_before_and_after_and_its_notes() {
    let mut fixture = deployment_fixture();
    fixture.data.protected.confirmation = Some(Box::new(scale_confirmation(
        8,
        Some(3),
        5,
        vec![
            WriteNote::Autoscaler {
                name: "api-cpu".to_string(),
            },
            WriteNote::ArgoCd {
                application: Some("shop".to_string()),
            },
        ],
    )));
    let html = render(fixture, popup_open(deployment_ui(), 8));
    assert!(html.contains("role=\"alertdialog\""));
    let popup = &html[html.find("protected-confirm").expect("the popup")..];
    let catalog = catalog();
    let line = catalog.text_with(
        keys::CONFIRM_SCALE_OBJECT,
        &[("kind", "Deployment"), ("name", "api")],
    );
    assert!(
        popup.contains(&format!(">{}<", esc(&line))),
        "the action line"
    );
    assert!(
        popup.contains(&format!("<code>{WRITE_UID}</code>")),
        "its uid"
    );
    assert!(popup.contains("<dt>Réplicas</dt>"));
    assert!(
        popup.contains("<code class=\"before\">3</code><span class=\"arrow\"> → </span><code class=\"after\">5</code>"),
        "3 → 5"
    );
    let autoscaler = catalog.text_with(keys::SCALE_NOTE_AUTOSCALER, &[("name", "api-cpu")]);
    let argo = catalog.text_with(keys::SCALE_NOTE_ARGO_APP, &[("application", "shop")]);
    in_order(
        popup,
        &["class=\"write-notes\"", &esc(&autoscaler), &esc(&argo)],
    );
    assert!(!popup.contains("<input"), "nothing to type");
    let submit = button_tag(popup, &format!(">{}</button>", esc("Mettre à l'échelle")));
    assert!(submit.contains("class=\"btn primary"), "{submit}");

    // Replicas not held: "—"; no note: no well.
    let mut fixture = deployment_fixture();
    fixture.data.protected.confirmation =
        Some(Box::new(scale_confirmation(9, None, 0, Vec::new())));
    let html = render(fixture, popup_open(deployment_ui(), 9));
    assert!(html.contains("<code class=\"before\">—</code>"));
    assert!(html.contains("<code class=\"after\">0</code>"));
    assert!(!html.contains("write-notes"));
}

#[test]
fn the_popup_of_a_restart_says_what_it_does() {
    let mut fixture = deployment_fixture();
    fixture.data.protected.confirmation = Some(Box::new(restart_confirmation(10)));
    let html = render(fixture, popup_open(deployment_ui(), 10));
    let popup = &html[html.find("protected-confirm").expect("the popup")..];
    let line = catalog().text_with(
        keys::CONFIRM_RESTART_OBJECT,
        &[("kind", "Deployment"), ("name", "api")],
    );
    assert!(
        popup.contains(&format!(">{}<", esc(&line))),
        "the action line"
    );
    assert!(popup.contains(&format!("<code>{WRITE_UID}</code>")));
    let rollout = catalog().text(keys::RESTART_ROLLOUT);
    assert!(popup.contains(&esc(&rollout)));
    assert!(!popup.contains("<dt>Réplicas</dt>"));
    let submit = button_tag(popup, ">Redémarrer</button>");
    assert!(submit.contains("class=\"btn primary"), "{submit}");
}

#[test]
fn the_answers_of_a_scale_or_a_restart_are_a_toast_or_a_banner() {
    let mut fixture = deployment_fixture();
    fixture.data.protected.apply(Event::WriteApplied {
        action: ProtectedAction::Scale {
            object: deployment(),
            replicas: 5,
        },
        kind_name: "Deployment".to_string(),
        job: None,
    });
    let html = render(fixture, deployment_ui());
    let catalog = catalog();
    let scaled = catalog.text_with(
        keys::SCALE_APPLIED,
        &[("kind", "Deployment"), ("name", "api"), ("replicas", "5")],
    );
    assert!(scaled.starts_with("Mise à l'échelle demandée"));
    assert!(html.contains(&format!(
        "<div class=\"toast on-slab\" role=\"status\">{}</div>",
        esc(&scaled)
    )));

    let mut fixture = deployment_fixture();
    fixture.data.protected.apply(Event::WriteApplied {
        action: ProtectedAction::Restart {
            object: deployment(),
        },
        kind_name: "Deployment".to_string(),
        job: None,
    });
    let html = render(fixture, deployment_ui());
    let restarted = catalog.text_with(
        keys::RESTART_APPLIED,
        &[("kind", "Deployment"), ("name", "api")],
    );
    assert!(restarted.starts_with("Redémarrage demandé"));
    assert!(html.contains(&esc(&restarted)));

    // Refused (422): the message of the code, the causes the server gave.
    let mut fixture = deployment_fixture();
    let params = Params::from([
        (param::KIND.to_string(), "Deployment".to_string()),
        (param::NAMESPACE.to_string(), "payments".to_string()),
        (param::NAME.to_string(), "api".to_string()),
    ]);
    fixture.data.protected.notice = Some(ProtectedNotice::Banner(ExecBanner {
        code: Code::ScaleInvalid,
        params: params.clone(),
        command: None,
        manual: false,
        causes: vec![EditCause {
            field: Some("spec.replicas".to_string()),
            reason: Some("FieldValueInvalid".to_string()),
            message: Some("must be less than or equal to 50".to_string()),
        }],
    }));
    let html = render(fixture, deployment_ui());
    let message = catalog.message(Code::ScaleInvalid, &params, NOW);
    assert!(html.contains(&esc(&message)), "{message}");
    assert!(html.contains("class=\"banner-causes\""));
    assert!(
        html.contains("<code>spec.replicas</code><span>must be less than or equal to 50</span>")
    );

    // Not sent, as the API is slowed down: nothing sends it by itself.
    let mut fixture = deployment_fixture();
    fixture.data.protected.notice = Some(ProtectedNotice::Banner(ExecBanner {
        code: Code::WatchThrottled,
        params: Params::new(),
        command: None,
        manual: false,
        causes: Vec::new(),
    }));
    let html = render(fixture, deployment_ui());
    assert!(html.contains(&esc("Ralenti par l'API (429)")), "{html}");
    assert!(!html.contains("elles-mêmes") && !html.contains(&esc("d'elles")));
}
