//! The menu of a row ("⋮", a right-click, ⇧F10), rendered headless: the items of the
//! action bar of its object with the same disabled reasons, the copies, then
//! "Supprimer…" last; an item sends what the button of the bar sends.

use dioxus::prelude::*;
use kd_api::protected::ProtectedAction;
use kd_api::resources::{
    CellValue, ColumnDef, ColumnType, GenericRow, KindCategory, KindList, KindView, ResourceId,
    ResourceKind,
};
use kd_api::rows::Severity;
use kd_api::view::TableId;
use kd_api::{Code, Command, Kind, ObjectKey, Params};
use kd_catalog::Catalog;
use kd_ui_dioxus::actions::ObjectAction;
use kd_ui_dioxus::fixture;
use kd_ui_dioxus::keys::Effect;
use kd_ui_dioxus::row_menu::{self, RowMenu};
use kd_ui_dioxus::source::{Fixture, Source};
use kd_ui_dioxus::state::{Screen, UiState};
use kd_ui_dioxus::table::ROW_HEIGHT;
use kd_ui_dioxus::ui::{App, AppContext};

/// The whole window for `fixture` and `ui`, in French.
fn render(fixture: Fixture, ui: UiState) -> String {
    let context = AppContext {
        source: Source::fixture(fixture),
        catalog: Catalog::french_utc(),
        preferences: None,
        initial: ui,
        downloads: None,
    };
    let mut dom = VirtualDom::new(App).with_root_context(context);
    dom.rebuild_in_place();
    dioxus_ssr::render(&dom)
}

/// The open menu of the page: from its element to the end of the page.
fn menu(html: &str) -> &str {
    let at = html.find("role=\"menu\"").expect("the open menu");
    &html[html[..at].rfind("<div").expect("its element")..]
}

/// The opening tag of the button of the item labelled `label`.
fn item<'a>(menu: &'a str, label: &str) -> &'a str {
    let at = menu
        .find(&format!("<span>{label}</span>"))
        .unwrap_or_else(|| panic!("{label}"));
    let start = menu[..at].rfind("<button").expect("its button");
    &menu[start..at]
}

/// `text` as the renderer escapes it in a text node (askama: `< > & ' "`).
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

fn services() -> ResourceId {
    ResourceId::of("", "services")
}

fn service(name: &str) -> ObjectKey {
    ObjectKey::namespaced(Kind::Resource(services()), "payments", name)
}

/// The Services table open with two Services.
fn services_fixture() -> Fixture {
    let id = services();
    let mut fixture = fixture::screen_two();
    fixture.kinds = std::sync::Arc::new(KindList {
        kinds: vec![ResourceKind {
            id,
            kind: Kind::Resource(id),
            name: "Service".to_string(),
            group: String::new(),
            version: "v1".to_string(),
            plural: "services".to_string(),
            namespaced: true,
            can_list: true,
            can_watch: true,
            category: KindCategory::Network,
            dedicated_page: false,
        }],
        ..KindList::default()
    });
    let mut view = KindView::closed();
    view.kind = Some(id);
    view.columns = vec![ColumnDef {
        name: "Name".to_string(),
        column_type: ColumnType::String,
        format: String::new(),
        priority: 0,
    }];
    view.primary_columns = 1;
    for name in ["api", "web"] {
        view.table.rows.push_back_mut(GenericRow {
            key: service(name),
            uid: None,
            resource_version: None,
            cells: vec![CellValue::Text(name.to_string())],
            primary_cells: 1,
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
    }
    view.table.unfiltered_count = 2;
    fixture.kind_view = std::sync::Arc::new(view);
    fixture
}

/// Every row of the Services table has its "⋮"; the menu of a Service has
/// "Redirection de port…", "Copier le nom", then "Supprimer…" last after a separator,
/// in the danger style (no Logs, no Shell). An item sends what the button of the bar
/// sends: the request of the port-forward dialog, of the confirmation popup.
#[test]
fn the_menu_of_a_service_row_lists_its_actions_and_an_item_sends_the_command() {
    let api = service("api");
    let mut ui = UiState::default();
    ui.show_screen(Screen::Kind(services()));
    ui.row_menu = Some(RowMenu::new(api.clone(), TableId::Resources));
    let html = render(services_fixture(), ui.clone());
    assert_eq!(html.matches("class=\"rmenu").count(), 2, "one per row");
    assert!(html.contains("aria-label=\"Actions sur web\""));
    assert!(
        html.contains("class=\"rmenu open\""),
        "the row of the open menu"
    );
    let menu = menu(&html);
    assert!(menu.contains("aria-label=\"Actions sur api\""));
    in_order(
        menu,
        &[
            "<span>Redirection de port…</span>",
            "<span>Copier le nom</span>",
            "class=\"pmenu-sep\"",
            "class=\"pmenu-item danger\"",
            "<span>Supprimer…</span>",
        ],
    );
    assert!(!menu.contains("<span>Logs</span>") && !menu.contains("<span>Shell</span>"));
    assert!(!item(menu, "Supprimer…").contains("disabled"));

    // A click on an item runs `run`, as Enter does.
    let fixture = services_fixture();
    let list = &fixture.kind_view.table;
    for (action, wanted) in [
        (
            ObjectAction::PortForward,
            Command::RequestPortForward {
                object: api.clone(),
                remote_port: None,
                local_port: None,
            },
        ),
        (
            ObjectAction::Delete,
            Command::RequestProtectedAction {
                action: ProtectedAction::Delete {
                    object: api.clone(),
                },
            },
        ),
    ] {
        let mut ui = ui.clone();
        let effects = row_menu::run(&mut ui, action, list);
        assert!(
            effects.contains(&Effect::Send {
                table: TableId::Resources,
                command: wanted.clone()
            }),
            "{action:?}: {effects:?}"
        );
        assert!(ui.row_menu.is_none(), "the menu closes");
    }
}

/// The menu of a Rollout that moves has more items than the one of a Rollout at rest. Near
/// the end of the list it opens over its row, high enough for the items it draws: it never
/// covers its row.
#[test]
fn the_menu_of_a_rollout_that_moves_does_not_cover_its_row() {
    let id = ResourceId::of("argoproj.io", kd_api::argo_rollout::ROLLOUTS);
    let rollout = |index: usize| {
        ObjectKey::namespaced(Kind::Resource(id), "checkout", &format!("api-{index}"))
    };
    let count = 12;
    let drawn = |phase: &str| {
        let mut fixture = services_fixture();
        let mut kinds = (*fixture.kinds).clone();
        kinds.kinds[0].id = id;
        kinds.kinds[0].kind = Kind::Resource(id);
        kinds.kinds[0].name = "Rollout".to_string();
        fixture.kinds = std::sync::Arc::new(kinds);
        let mut view = (*fixture.kind_view).clone();
        view.kind = Some(id);
        let name = view.columns[0].clone();
        view.columns.push(ColumnDef {
            name: "Phase".to_string(),
            ..name
        });
        view.primary_columns = 2;
        let row = view.table.rows.first().cloned().expect("a row");
        view.table.rows = Default::default();
        for index in 0..count {
            view.table.rows.push_back_mut(GenericRow {
                key: rollout(index),
                cells: vec![
                    CellValue::Text(format!("api-{index}")),
                    CellValue::Text(phase.to_string()),
                ],
                primary_cells: 2,
                ..row.clone()
            });
        }
        view.table.unfiltered_count = 12;
        fixture.kind_view = std::sync::Arc::new(view);
        let mut ui = UiState::default();
        ui.show_screen(Screen::Kind(id));
        ui.table_mut(TableId::Resources).viewport_height = count as f64 * ROW_HEIGHT;
        ui.row_menu = Some(RowMenu::new(rollout(count - 1), TableId::Resources));
        let html = render(fixture, ui);
        let menu = menu(&html);
        let top = menu.split("top:").nth(1).expect("its place");
        let top: f64 = top[..top.find("px").expect("in pixels")]
            .trim()
            .parse()
            .expect("a number");
        (menu.matches("role=\"menuitem\"").count(), top)
    };
    let row_top = f64::from(kd_tokens::layout::TABLE_HEADER_HEIGHT) + 11.0 * ROW_HEIGHT;
    let (rest, _) = drawn("Healthy");
    let (moves, _) = drawn("Paused");
    assert!(moves > rest, "{moves} items, {rest} at rest");
    for phase in ["Healthy", "Paused"] {
        let (items, top) = drawn(phase);
        let bottom = top + 32.0 * items as f64;
        assert!(
            bottom <= row_top,
            "{phase}: {bottom} px, its row at {row_top}"
        );
    }
}

/// The menu of a Pod row: Logs, Shell, "Redirection de port…", the two copies, then
/// "Supprimer…". Without a confirmed identity, Shell (and the other gated items) are
/// disabled with the reason of the bar, in their tooltip and accessible description.
#[test]
fn the_menu_of_a_pod_row_disables_shell_with_its_reason() {
    let pod = fixture::screen_two_pods()
        .selected
        .clone()
        .expect("a selected Pod");
    let mut fixture = fixture::screen_two();
    fixture.status.connection.identity = kd_api::connection::IdentityStatus::Unconfirmed;
    let ui = UiState {
        row_menu: Some(RowMenu {
            chain: true,
            ..RowMenu::new(pod, TableId::Pods)
        }),
        ..UiState::default()
    };
    let html = render(fixture, ui);
    let menu = menu(&html);
    in_order(
        menu,
        &[
            "<span>Logs</span>",
            "<span>Shell</span>",
            "<span>Redirection de port…</span>",
            "<span>Copier le nom</span>",
            "<span>Copier la chaîne</span>",
            "class=\"pmenu-sep\"",
            "<span>Supprimer…</span>",
        ],
    );
    let reason = Catalog::french_utc().message(
        Code::ProtectedIdentityUnconfirmed,
        &Params::new(),
        fixture::NOW,
    );
    let shell = item(menu, "Shell");
    assert!(shell.contains("aria-disabled=\"true\""), "{shell}");
    assert!(
        shell.contains("aria-describedby=\"row-menu-exec-reason\""),
        "{shell}"
    );
    assert!(menu.contains(&format!(
        "<span id=\"row-menu-exec-reason\" class=\"protected-reason vh\">{}</span>",
        esc(&reason)
    )));
    // The reason is the tooltip of the item.
    let wrapper = &menu[..menu.find("<span>Shell</span>").expect("Shell")];
    let wrapper = &wrapper[wrapper.rfind("class=\"pmenu-exec\"").expect("its wrapper")..];
    assert!(wrapper.contains("title=\""), "{wrapper}");
    for label in ["Redirection de port…", "Supprimer…"] {
        assert!(
            item(menu, label).contains("aria-disabled=\"true\""),
            "{label}"
        );
    }
    for label in ["Logs", "Copier le nom", "Copier la chaîne"] {
        assert!(!item(menu, label).contains("disabled"), "{label}");
    }
}

/// A row that was deleted stays greyed in a frozen list: its actions are off as on the page of
/// a deleted object. What the app holds of it is still read and copied.
#[test]
fn the_menu_of_a_deleted_row_disables_its_actions() {
    let opened = |deleted: bool| {
        let mut fixture = fixture::screen_two();
        let pods = std::sync::Arc::make_mut(&mut fixture.pods);
        let mut row = pods.rows.first().expect("a row").clone();
        row.deleted = deleted;
        pods.greyed = u32::from(deleted);
        pods.rows.set_mut(0, row.clone());
        let menu = RowMenu {
            chain: true,
            ..RowMenu::new(row.key, TableId::Pods)
        };
        let ui = UiState {
            row_menu: Some(menu),
            ..UiState::default()
        };
        render(fixture, ui)
    };
    let actions = ["Shell", "Redirection de port…", "Éditer", "Supprimer…"];
    let there = opened(false);
    for label in actions {
        assert!(!item(menu(&there), label).contains("disabled"), "{label}");
    }
    let gone = opened(true);
    for label in actions {
        assert!(
            item(menu(&gone), label).contains("aria-disabled=\"true\""),
            "{label}"
        );
    }
    let reason = format!("title=\"{}\"", esc("Cet objet n'existe plus"));
    assert_eq!(menu(&gone).matches(&reason).count(), actions.len());
    for label in ["Logs", "Copier le nom", "Copier la chaîne"] {
        assert!(!item(menu(&gone), label).contains("disabled"), "{label}");
    }

    // A generic kind.
    let api = service("api");
    let mut fixture = services_fixture();
    let table = &mut std::sync::Arc::make_mut(&mut fixture.kind_view).table;
    let mut row = table.rows.first().expect("a row").clone();
    row.deleted = true;
    table.rows.set_mut(0, row);
    table.greyed = 1;
    let mut ui = UiState::default();
    ui.show_screen(Screen::Kind(services()));
    ui.row_menu = Some(RowMenu::new(api, TableId::Resources));
    let html = render(fixture, ui);
    assert!(item(menu(&html), "Supprimer…").contains("aria-disabled=\"true\""));
}

/// The rows of the Issues screen have the "⋮" of their cause; its menu opens under it,
/// in the row.
#[test]
fn an_issue_row_has_the_menu_of_its_cause() {
    let list = fixture::issue_list();
    let mut ui = fixture::issues_ui();
    let issue = kd_ui_dioxus::issues::shown(Some(&list), &ui.issues)
        .expect("an issue highlighted")
        .clone();
    ui.row_menu = kd_ui_dioxus::issues::row_menu(&issue);
    let html = render(fixture::issues_view(), ui);
    let row = &html[html.find("class=\"irow on").expect("the highlighted row")..];
    let menu_at = row.find("role=\"menu\"").expect("the menu in the row");
    let next_row = row[1..]
        .find("class=\"irow")
        .map_or(usize::MAX, |at| at + 1);
    assert!(menu_at < next_row, "under the ⋮ of its row");
    assert!(html.matches("class=\"rmenu").count() > 1, "every row");
}
