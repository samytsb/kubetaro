//! The checked rows of a list and the group actions on screen (V10, L8), rendered headless
//! with dioxus-ssr in French, each page twice:
//! - the boxes: every row and the header have one, a checked row says so without being the
//!   current one, a deleted row has none;
//! - the bar: how many, how many are hidden, the actions of the kind in order; the menu of
//!   a checked row is the one of the group;
//! - the popup: every object is written before anything is sent; it counts the answers on
//!   the line of its buttons; what was not accepted stays, reason by reason, and a request
//!   without an answer is never said refused.
//!
//! With `KD_DIOXUS_DUMP_DIR` the pages are written, the longest languages, the night and the
//! smallest window too.

use dioxus::prelude::*;
use kd_api::codes::param;
use kd_api::connection::ConnectionState;
use kd_api::group::{GroupAction, GroupEnd, GroupReason};
use kd_api::view::TableId;
use kd_api::{Code, ObjectKey, Params};
use kd_catalog::{Catalog, Locale};
use kd_tokens::room::Light;
use kd_ui_dioxus::fixture::fleet::dump_page_at;
use kd_ui_dioxus::fixture::group::{
    checked_pods, checks, confirmation, cron_jobs, delete_pods, deployments, forbidden, nodes,
    pods, pods_ui, popup_open, progress, report, uid,
};
use kd_ui_dioxus::fixture::{SELECTED_POD, detail_pod, detail_ui};
use kd_ui_dioxus::group::GroupScale;
use kd_ui_dioxus::protected::Toast;
use kd_ui_dioxus::row_menu::RowMenu;
use kd_ui_dioxus::source::{Fixture, Source};
use kd_ui_dioxus::state::{UiState, WindowSize};
use kd_ui_dioxus::ui::{App, AppContext};

const WINDOW: WindowSize = WindowSize {
    width: 1440.0,
    height: 900.0,
};

const SMALL: WindowSize = WindowSize {
    width: 1100.0,
    height: 700.0,
};

/// Renders the page `name` twice, as the window does at each tick of the clock: a list where
/// some elements have a key and others none stops there, not here.
fn render_in(name: &str, fixture: Fixture, mut ui: UiState, locale: Locale) -> String {
    let source = Source::fixture(fixture);
    let catalog = Catalog::french_utc().with_locale(locale);
    let window = ui.window;
    ui.language = locale;
    let context = AppContext {
        source: source.clone(),
        catalog: catalog.clone(),
        preferences: None,
        initial: ui,
        downloads: None,
    };
    let mut dom = VirtualDom::new(App).with_root_context(context);
    dom.rebuild_in_place();
    let html = dioxus_ssr::render(&dom);
    dom.mark_all_dirty();
    dom.render_immediate_to_vec();
    assert_eq!(dioxus_ssr::render(&dom).len(), html.len(), "{name}");
    dump_page_at(name, &html, &catalog, window);
    html
}

fn render(name: &str, page: (Fixture, UiState)) -> String {
    let (fixture, mut ui) = page;
    ui.window = WINDOW;
    render_in(name, fixture, ui, Locale::Fr)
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
        let part = esc(part);
        let at = text[last..]
            .find(&part)
            .unwrap_or_else(|| panic!("{part} missing or out of order in {text}"));
        last += at + part.len();
    }
}

/// From the first `from` to the next `to`.
fn between<'a>(html: &'a str, from: &str, to: &str) -> &'a str {
    let start = html
        .find(from)
        .unwrap_or_else(|| panic!("no {from:?} in the page"));
    let end = html[start..].find(to).map_or(html.len(), |end| start + end);
    &html[start..end]
}

/// The text of `html`, a space in place of each tag.
fn text_of(html: &str) -> String {
    let mut text = String::new();
    let mut tag = false;
    for c in html.chars() {
        match c {
            '<' => tag = true,
            '>' => {
                tag = false;
                text.push(' ');
            }
            _ if !tag => text.push(c),
            _ => {}
        }
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn bar(html: &str) -> &str {
    between(html, "class=\"selbar-slot\"", "class=\"act clear\"")
}

fn popup(html: &str) -> &str {
    &html[html.find("protected-confirm group").expect("the popup")..]
}

/// The tag that starts at the last `<button` before `text`.
fn button_tag<'a>(html: &'a str, text: &str) -> &'a str {
    let at = html
        .find(text)
        .unwrap_or_else(|| panic!("no {text:?} in the page"));
    let start = html[..at].rfind("<button").expect("a button");
    &html[start..at]
}

// ------------------------------------------------------------------ the pages

fn five_pods() -> (Fixture, UiState) {
    (pods(&checked_pods(), 0), pods_ui())
}

/// Seven checked, two of them hidden by the filter.
fn hidden_rows() -> (Fixture, UiState) {
    let mut keys = checked_pods();
    for name in ["checkout-api-1", "checkout-api-2"] {
        keys.push(ObjectKey::namespaced(kd_api::Kind::Pod, "checkout", name));
    }
    (pods(&keys, 2), pods_ui())
}

/// A generic list whose checked rows are 1 000, 998 of them hidden by the filter.
fn some_hidden(page: (Fixture, UiState)) -> (Fixture, UiState) {
    let (mut fixture, ui) = page;
    let mut view = (*fixture.kind_view).clone();
    let first = view.table.rows.first().expect("a row").key.clone();
    let mut keys: Vec<ObjectKey> = view.table.checks.keys.iter().cloned().collect();
    let hidden = 1_000 - keys.len();
    keys.extend((0..hidden).map(|index| ObjectKey {
        name: format!("hidden-{index:04}"),
        ..first.clone()
    }));
    view.table.checks = checks(&keys, u32::try_from(hidden).expect("a small count"));
    fixture.kind_view = std::sync::Arc::new(view);
    (fixture, ui)
}

/// The menu of the third checked row.
fn menu() -> (Fixture, UiState) {
    let (fixture, mut ui) = five_pods();
    let key = checked_pods().remove(2);
    ui.row_menu = Some(RowMenu {
        group: true,
        ..RowMenu::new(key, TableId::Pods)
    });
    (fixture, ui)
}

fn asking() -> (Fixture, UiState) {
    let (mut fixture, ui) = five_pods();
    fixture.data.protected.group.confirmation = Some(std::sync::Arc::new(delete_pods()));
    let ui = popup_open(&fixture, ui);
    (fixture, ui)
}

/// Sixty Pods in nine namespaces: the names scroll in their box.
fn asking_many() -> (Fixture, UiState) {
    let keys: Vec<ObjectKey> = (0..60)
        .map(|index| {
            let namespace = format!("team-{}", index % 9);
            ObjectKey::namespaced(kd_api::Kind::Pod, &namespace, &format!("worker-{index:02}"))
        })
        .collect();
    let mut fixture = pods(&keys, 60);
    let confirmation = kd_api::group::GroupConfirmation {
        notes: delete_pods().notes,
        skipped: delete_pods().skipped,
        ..confirmation(GroupAction::Delete, "Pod", TableId::Pods, &keys)
    };
    fixture.data.protected.group.confirmation = Some(std::sync::Arc::new(confirmation));
    let ui = popup_open(&fixture, pods_ui());
    (fixture, ui)
}

/// Three answers of five, one of them a refusal, one request in flight.
fn sending() -> (Fixture, UiState) {
    let (mut fixture, ui) = asking();
    fixture.data.protected.group.progress = Some(progress(5, 2, 1, 1));
    let ui = popup_open(&fixture, ui);
    (fixture, ui)
}

/// The accepted rows are unchecked by the host at the end: only `keys` stay checked.
fn stay_checked(fixture: &mut Fixture, keys: &[ObjectKey]) {
    let mut view = (*fixture.pods).clone();
    view.checks = checks(keys, 0);
    fixture.pods = std::sync::Arc::new(view);
}

/// Escape was pressed: one answer is still awaited.
fn stopping() -> (Fixture, UiState) {
    let (fixture, mut ui) = sending();
    ui.protected.popup.stop_sent = true;
    (fixture, ui)
}

/// One refused, the others accepted.
fn result() -> (Fixture, UiState) {
    let (mut fixture, ui) = asking();
    let refused = checked_pods().remove(2);
    stay_checked(&mut fixture, std::slice::from_ref(&refused));
    let refused = vec![forbidden(vec![refused])];
    fixture.data.protected.group.report = Some(std::sync::Arc::new(report(
        refused,
        Vec::new(),
        GroupEnd::Done,
    )));
    let ui = popup_open(&fixture, ui);
    (fixture, ui)
}

/// One refused, two without an answer, one not sent, the connection lost.
fn mixed_result() -> (Fixture, UiState) {
    let (mut fixture, ui) = asking();
    let mut keys = checked_pods();
    keys.remove(3);
    stay_checked(&mut fixture, &keys);
    let silent = GroupReason {
        code: Code::DeleteNoAnswer,
        params: Params::new(),
        objects: keys[1..3].to_vec(),
        causes: Vec::new(),
    };
    fixture.data.protected.group.report = Some(std::sync::Arc::new(report(
        vec![forbidden(vec![keys[0].clone()]), silent],
        vec![keys[3].clone()],
        GroupEnd::Disconnected,
    )));
    let ui = popup_open(&fixture, ui);
    (fixture, ui)
}

/// The popup of `action` on the checked rows of a generic list.
fn write(page: (Fixture, UiState), action: GroupAction, kind: &str) -> (Fixture, UiState) {
    let (mut fixture, ui) = page;
    let table = &fixture.kind_view.table;
    let keys: Vec<ObjectKey> = table
        .rows
        .iter()
        .map(|row| row.key.clone())
        .filter(|key| table.checks.keys.contains(key))
        .collect();
    let confirmation = confirmation(action, kind, TableId::Resources, &keys);
    fixture.data.protected.group.confirmation = Some(std::sync::Arc::new(confirmation));
    let ui = popup_open(&fixture, ui);
    (fixture, ui)
}

fn scale_field() -> (Fixture, UiState) {
    let (fixture, mut ui) = deployments();
    ui.protected.group.scale = Some(GroupScale {
        table: TableId::Resources,
        value: "5".to_string(),
    });
    (fixture, ui)
}

/// "5 noms copiés" over the bar.
fn copied() -> (Fixture, UiState) {
    let (mut fixture, ui) = five_pods();
    fixture.data.protected.names_copied(5);
    (fixture, ui)
}

/// A page and the state it opens in.
type Page = fn() -> (Fixture, UiState);

const PAGES: [(&str, Page); 21] = [
    ("group-pods", five_pods),
    ("group-hidden", hidden_rows),
    ("group-deployments", deployments),
    ("group-nodes", nodes),
    ("group-menu", menu),
    ("group-deployments-hidden", || some_hidden(deployments())),
    ("group-nodes-hidden", || some_hidden(nodes())),
    ("group-cron", cron_jobs),
    ("group-cron-hidden", || some_hidden(cron_jobs())),
    ("group-copied", copied),
    ("group-sheet", || {
        let (fixture, mut ui) = five_pods();
        ui.shortcuts_open = true;
        (fixture, ui)
    }),
    ("group-asking", asking),
    ("group-asking-many", asking_many),
    ("group-sending", sending),
    ("group-stopping", stopping),
    ("group-result", result),
    ("group-result-mixed", mixed_result),
    ("group-scale-field", scale_field),
    ("group-scale", || {
        write(
            deployments(),
            GroupAction::Scale { replicas: 5 },
            "Deployment",
        )
    }),
    ("group-trigger", || {
        write(cron_jobs(), GroupAction::Trigger, "CronJob")
    }),
    ("group-cordon", || {
        let action = GroupAction::Cordon {
            unschedulable: true,
        };
        write(nodes(), action, "Node")
    }),
];

/// The boxes: one per row and one in the header; a checked row says it is, and the current
/// row is another state.
#[test]
fn each_row_has_its_box_and_a_checked_row_is_not_the_current_one() {
    let html = render("group-pods", five_pods());
    let table = &html[html.find("class=\"table checking\"").expect("the list")..];
    let count = |needle: &str| table.matches(needle).count();
    assert_eq!(count("aria-checked=\"true\""), 5);
    assert_eq!(count("aria-checked=\"mixed\""), 1, "the header: some rows");
    assert_eq!(count("aria-selected=\"true\""), 1);
    assert_eq!(
        count("title=\"Sélectionner toutes les lignes affichées\""),
        1
    );
    let row = |name: &str| {
        let at = table
            .find(&format!("Sélectionner {name}"))
            .expect("its box");
        let start = table[..at].rfind("role=\"row\"").expect("its row");
        let start = table[..start].rfind("<div").expect("its tag");
        &table[start..at]
    };
    assert!(row(SELECTED_POD).contains(" sel"));
    assert!(
        !row(SELECTED_POD).contains("checked\""),
        "current, not checked"
    );
    let checked = row("opensearch-data-2");
    assert!(checked.contains(" checked"));
    assert!(!checked.contains(" sel"), "checked, not current");
    assert!(!checked.contains(" joined"), "no checked row under it");
    // A row whose object is gone keeps the place, without a box.
    let (mut fixture, ui) = five_pods();
    let mut view = (*fixture.pods).clone();
    let mut gone = view.rows.get(10).expect("a row").clone();
    gone.deleted = true;
    let name = gone.key.name.clone();
    view.rows.set_mut(10, gone);
    fixture.pods = std::sync::Arc::new(view);
    let html = render("group-deleted", (fixture, ui));
    assert!(html.contains("class=\"rcheck none\""));
    assert!(!html.contains(&format!("Sélectionner {name}")));
    // Nothing checked: no bar, no room for it.
    let html = render("group-none", (pods(&[], 0), pods_ui()));
    assert!(!html.contains("selbar") && !html.contains("table checking"));
}

/// Checked rows that follow each other are one block: each but the last says that another one is
/// under it. The current row is never in the block.
#[test]
fn checked_rows_that_follow_each_other_are_one_block() {
    let joined = |html: &str| html.matches("checked joined").count();
    let (fixture, _) = five_pods();
    let rows: Vec<ObjectKey> = fixture
        .pods
        .rows
        .iter()
        .map(|row| row.key.clone())
        .collect();
    let current = rows
        .iter()
        .position(|key| key.name == SELECTED_POD)
        .expect("the current row");
    let around = &rows[current + 1..current + 4];
    assert_eq!(
        joined(&render("group-block", (pods(around, 0), pods_ui()))),
        2
    );
    let with_current = &rows[current..current + 3];
    assert_eq!(
        joined(&render(
            "group-block-current",
            (pods(with_current, 0), pods_ui())
        )),
        1,
        "two rows under the current one"
    );
    let html = render("group-block-kind", deployments());
    let table = &html[html.find("class=\"table checking\"").expect("the list")..];
    assert_eq!(table.matches("aria-checked=\"true\"").count(), 3);
    assert_eq!(joined(&html), 2);
}

/// The bar counts, says how many are hidden, and has the actions of the kind in order.
#[test]
fn the_bar_counts_and_has_the_actions_of_the_kind_then_the_copy_then_the_delete() {
    let html = render("group-hidden", hidden_rows());
    let text = text_of(bar(&html));
    assert!(text.contains("7 Pods sélectionnés"), "{text}");
    assert!(text.contains("dont 2 masqués par le filtre"), "{text}");
    in_order(bar(&html), &["Copier les noms", "Supprimer…"]);
    assert!(!text.contains("Redémarrer"));
    for (page, count, labels) in [
        (
            deployments(),
            "3 Deployments",
            ["Redémarrer…", "Mettre à l'échelle…"],
        ),
        (nodes(), "2 Nodes", ["Cordonner…", "Décordonner…"]),
        (cron_jobs(), "3 CronJobs", ["Suspendre…", "Reprendre…"]),
    ] {
        let html = render("group-kind", page);
        let bar = bar(&html);
        assert!(text_of(bar).contains(count), "{count}: {}", text_of(bar));
        in_order(bar, &labels);
        in_order(bar, &[labels[1], "Copier les noms", "Supprimer…"]);
        if count == "3 CronJobs" {
            in_order(bar, &["Déclencher…", "Suspendre…"]);
        }
        assert!(!text_of(bar).contains("masqué"));
    }
    // One row: the actions that apply to its state, as in its own menu.
    let (mut fixture, ui) = nodes();
    let mut view = (*fixture.kind_view).clone();
    let first = view.table.rows.first().expect("a Node").key.clone();
    view.table.checks = checks(&[first], 0);
    fixture.kind_view = std::sync::Arc::new(view);
    let html = render("group-one", (fixture, ui));
    let text = text_of(bar(&html));
    assert!(text.contains("1 Node sélectionné"), "{text}");
    assert!(text.contains("Cordonner…") && !text.contains("Décordonner…"));
}

/// A detail stands in the place of the list: no bar under it, and the rows stay checked for
/// the way back.
#[test]
fn a_detail_has_no_bar_of_the_checked_rows() {
    assert!(render("group-list", five_pods()).contains("selbar"));
    let (fixture, mut ui) = five_pods();
    ui.detail = detail_ui(detail_pod(), kd_api::detail::DetailTab::Overview).detail;
    assert!(!render("group-under-a-detail", (fixture, ui)).contains("selbar"));
}

/// Offline, or over the limit, the writes are dimmed with the reason; the names can still
/// be copied.
#[test]
fn a_blocked_action_of_the_bar_says_why() {
    let (mut fixture, ui) = five_pods();
    fixture.status.connection.state = ConnectionState::Offline;
    let html = render("group-offline", (fixture, ui));
    let delete = button_tag(bar(&html), "class=\"t\">Supprimer…");
    assert!(delete.contains("aria-disabled=\"true\""), "{delete}");
    assert!(delete.contains("aria-describedby=\"kd-selbar-reason-1\""));
    let copy = button_tag(bar(&html), "class=\"t\">Copier les noms");
    assert!(copy.contains("aria-disabled=\"false\""), "{copy}");
    let keys: Vec<ObjectKey> = (0..1_001)
        .map(|index| ObjectKey::namespaced(kd_api::Kind::Pod, "load", &format!("pod-{index}")))
        .collect();
    let html = render("group-too-many", (pods(&keys, 1_001), pods_ui()));
    let text = text_of(bar(&html));
    assert!(text.contains("au plus par action"), "{text}");
    let delete = button_tag(bar(&html), "class=\"t\">Supprimer…");
    assert!(delete.contains("aria-disabled=\"true\""), "{delete}");
}

/// The word of a kind in a count is the one of Kubernetes, never translated.
#[test]
fn a_count_of_objects_uses_the_plural_of_the_kind() {
    use kd_api::resources::{KindCategory, KindList, ResourceId, ResourceKind};
    use kd_ui_dioxus::group::kind_word;
    let kind = |name: &str, plural: &str| {
        let id = ResourceId::of("", plural);
        ResourceKind {
            id,
            kind: kd_api::Kind::Resource(id),
            name: name.to_string(),
            group: String::new(),
            version: "v1".to_string(),
            plural: plural.to_string(),
            namespaced: true,
            can_list: true,
            can_watch: true,
            category: KindCategory::Network,
            dedicated_page: false,
        }
    };
    let kinds = KindList {
        kinds: vec![
            kind("NetworkPolicy", "networkpolicies"),
            kind("Ingress", "ingresses"),
            kind("Endpoints", "endpoints"),
        ],
        ..KindList::default()
    };
    let catalog = Catalog::french_utc();
    for (name, count, word) in [
        ("NetworkPolicy", 1, "NetworkPolicy"),
        ("NetworkPolicy", 3, "NetworkPolicies"),
        ("Ingress", 2, "Ingresses"),
        ("Endpoints", 2, "Endpoints"),
        ("Widget", 2, "Widgets"),
    ] {
        assert_eq!(kind_word(&catalog, &kinds, name, count), word);
    }
}

/// The menu of a checked row counts the group first, then has the order of the bar.
#[test]
fn the_menu_of_a_checked_row_says_it_is_the_one_of_the_group() {
    let html = render("group-menu", menu());
    let menu = &html[html.find("role=\"menu\"").expect("the menu")..];
    in_order(
        menu,
        &["5 Pods sélectionnés", "Copier les noms", "Supprimer…"],
    );
    assert!(!menu.contains("Copier le nom<"), "not the menu of one row");
}

/// Before anything is sent: every object with its uid, the context, the identity, what is
/// left out and what cannot be undone. The button is the last thing.
#[test]
fn the_popup_writes_every_object_before_anything_is_sent() {
    let html = render("group-asking", asking());
    let popup = popup(&html);
    in_order(
        popup,
        &[
            "Supprimer 5 Pods",
            kd_ui_dioxus::protected::fixture::CONTEXT,
            kd_ui_dioxus::protected::fixture::IDENTITY,
            "1 objet ignoré",
            "prometheus-k8s-1",
            "3 objets sont gérés par un contrôleur",
            "Une suppression ne s'annule pas",
            "Annuler",
            "Supprimer",
        ],
    );
    for (index, key) in checked_pods().iter().enumerate() {
        assert!(popup.contains(&key.name), "{}", key.name);
        let uid = uid(index);
        assert!(popup.contains(&format!("UID {uid}\"")), "the whole uid");
        assert!(popup.contains(&format!(">{}<", &uid[..8])), "its start");
    }
    assert!(!popup.contains("progressbar"));
    assert!(popup.contains("<code>batch</code> <span class=\"n\">1<"));
    // Every name left out is in the tooltip of the names: on the line, it would be its name
    // for a screen reader, in the place of the reason.
    assert!(popup.contains("<p>1 objet ignoré"));
    assert!(popup.contains("<code title=\"monitoring/prometheus-k8s-1\">"));
    // The reason ends before the names begin.
    let said = text_of(popup);
    assert!(said.contains(" · monitoring/prometheus-k8s-1"), "{said}");
    // The other actions: the new count of each object, the Job each CronJob gets.
    let scale = GroupAction::Scale { replicas: 5 };
    let html = render("group-scale", write(deployments(), scale, "Deployment"));
    let text = text_of(self::popup(&html));
    assert!(
        text.contains("Mettre à l&#39;échelle 3 Deployments"),
        "{text}"
    );
    for line in ["1 → 5", "2 → 5", "3 → 5"] {
        assert!(text.contains(line), "{line}: {text}");
    }
    let html = render(
        "group-trigger",
        write(cron_jobs(), GroupAction::Trigger, "CronJob"),
    );
    let text = text_of(self::popup(&html));
    assert!(text.contains("backup-manual-tq6nv0") && text.contains("Créer 3 Jobs"));
}

/// A name from the cluster cannot reverse or hide the text around it.
#[test]
fn the_popup_cleans_the_names_of_the_cluster() {
    let (mut fixture, ui) = five_pods();
    let mut confirmation = delete_pods();
    confirmation.objects[0].name = "api\u{202e}dorp".to_string();
    fixture.data.protected.group.confirmation = Some(std::sync::Arc::new(confirmation));
    let ui = popup_open(&fixture, ui);
    let html = render("group-odd-name", (fixture, ui));
    assert!(!popup(&html).contains('\u{202e}'));
}

/// While it sends: the numbers on the line of the buttons, the action off, "Arrêter" on
/// until it was pressed or everything is sent.
#[test]
fn the_popup_counts_the_answers_and_arreter_is_dimmed_once_nothing_is_left_to_stop() {
    let html = render("group-sending", sending());
    let sent = popup(&html);
    in_order(sent, &["3 sur 5", "1 non accepté", "Arrêter", "Supprimer"]);
    assert!(!button_tag(sent, "Arrêter").contains("aria-disabled"));
    assert!(button_tag(sent, ">Supprimer</button>").contains("disabled"));
    let html = render("group-stopping", stopping());
    let text = text_of(popup(&html));
    assert!(text.contains("Arrêt… 1 réponse attendue"), "{text}");
    assert!(button_tag(popup(&html), "Arrêter").contains("aria-disabled=\"true\""));
    let (mut fixture, ui) = asking();
    fixture.data.protected.group.progress = Some(progress(5, 2, 0, 3));
    let ui = popup_open(&fixture, ui);
    let html = render("group-all-sent", (fixture, ui));
    assert!(button_tag(popup(&html), "Arrêter").contains("aria-disabled=\"true\""));
}

/// The result: a request without an answer is never said refused, and what was not
/// accepted stays checked.
#[test]
fn the_result_says_refused_without_an_answer_and_not_sent_apart() {
    let html = render("group-result-mixed", mixed_result());
    let popup = popup(&html);
    in_order(
        popup,
        &[
            "1 accepté sur 5",
            "Supprimer 5 Pods",
            "1 refusé",
            "etl-loader-6b9c7d4f8-v5k2s",
            "2 sans réponse du cluster\u{a0}: ces objets ont peut-être été supprimés",
            "payments-webhook-84f5c9-h7k3n",
            "1 non envoyé",
            "connexion perdue",
            "opensearch-data-2",
            "Ce qui n'a pas été accepté reste sélectionné",
            "Fermer",
        ],
    );
    let silent = between(popup, "class=\"group-refusal silent\"", "</section>");
    assert!(!silent.contains("refusé"), "{silent}");
    assert!(!silent.contains("Pas de réponse"), "said once: {silent}");
    assert!(popup.contains("kubectl auth can-i delete pods -n data"));
}

/// A delete that a policy of the cluster refuses answers 422: it is refused, and an error of the
/// cluster is not.
#[test]
fn a_delete_that_a_policy_refuses_is_said_refused() {
    let line = |status: &str| {
        let (mut fixture, ui) = asking();
        let keys = checked_pods();
        stay_checked(&mut fixture, &keys);
        let reason = GroupReason {
            code: Code::DeleteFailed,
            params: Params::from([(param::STATUS.to_string(), status.to_string())]),
            objects: keys[..1].to_vec(),
            causes: Vec::new(),
        };
        fixture.data.protected.group.report = Some(std::sync::Arc::new(report(
            vec![reason],
            Vec::new(),
            GroupEnd::Done,
        )));
        let ui = popup_open(&fixture, ui);
        let html = render(&format!("group-delete-{status}"), (fixture, ui));
        let line = between(popup(&html), "class=\"why\">", "</p>");
        line.trim_start_matches("class=\"why\">").to_string()
    };
    let reason = |status: &str| format!("\u{a0}: Échec de la suppression (HTTP {status})");
    assert_eq!(line("422"), format!("1 refusé{}", reason("422")));
    assert_eq!(line("500"), format!("1 en échec{}", reason("500")));
}

/// What the network cut is not sent again by itself.
#[test]
fn a_reason_of_the_network_promises_no_new_try() {
    let (mut fixture, ui) = asking();
    let keys = checked_pods();
    stay_checked(&mut fixture, &keys);
    let cut = GroupReason {
        code: Code::WatchUnreachable,
        params: Params::new(),
        objects: keys,
        causes: Vec::new(),
    };
    fixture.data.protected.group.report = Some(std::sync::Arc::new(report(
        vec![cut],
        Vec::new(),
        GroupEnd::Done,
    )));
    let ui = popup_open(&fixture, ui);
    let html = render("group-cut", (fixture, ui));
    assert!(html.contains("Serveur injoignable"), "{html}");
    assert!(!html.contains("Nouvelle tentative"));
}

/// The host clears every check when the identity changes: the result does not say that
/// something is still checked.
#[test]
fn the_result_promises_no_check_after_another_identity() {
    let (mut fixture, ui) = asking();
    fixture.data.protected.group.report = Some(std::sync::Arc::new(report(
        Vec::new(),
        checked_pods(),
        GroupEnd::IdentityChanged,
    )));
    let ui = popup_open(&fixture, ui);
    let html = render("group-result-identity", (fixture, ui));
    let popup = popup(&html);
    in_order(popup, &["l'identité a changé", "Fermer"]);
    assert!(!popup.contains("reste sélectionné"), "{popup}");
}

/// Everything accepted: no popup, one toast. The drawer of a deleted object closes; the one
/// of an object the cluster kept does not.
#[test]
fn a_group_accepted_whole_leaves_one_toast() {
    use kd_api::Event;
    use kd_ui_dioxus::group::takes_drawer;

    let (mut fixture, _) = asking();
    let group = &mut fixture.data.protected.group;
    let whole = report(Vec::new(), Vec::new(), GroupEnd::Done);
    let toast = group.apply(Event::GroupFinished {
        report: Box::new(whole),
    });
    assert_eq!(
        toast,
        Some(Toast::Group {
            action: GroupAction::Delete,
            kind: "Pod".to_string(),
            count: 5
        })
    );
    assert!(group.confirmation.is_none() && group.report.is_none());
    let keys = checked_pods();
    for (kept, closes) in [(&keys[0], true), (&keys[1], false)] {
        let (mut fixture, mut ui) = asking();
        let group = &mut fixture.data.protected.group;
        let refused = vec![forbidden(vec![keys[1].clone()])];
        group.apply(Event::GroupFinished {
            report: Box::new(report(refused, Vec::new(), GroupEnd::Done)),
        });
        ui.protected.group.kind = Some(kd_api::Kind::Pod);
        ui.detail = detail_ui(kept.clone(), kd_api::detail::DetailTab::Overview).detail;
        assert_eq!(takes_drawer(&ui, group), closes, "{}", kept.name);
        assert!(!takes_drawer(&ui, group), "once");
    }
}

/// The popup never becomes easier to send than the one of a single object: "Annuler" has
/// the focus, the action ignores 500 ms, it is sent once. Then Escape stops, and the
/// result does not close on the press meant for "Arrêter".
#[test]
fn the_popup_of_a_group_has_the_guards_of_the_others() {
    use kd_api::Command;
    use kd_ui_dioxus::fixture::group::REQUEST;
    use kd_ui_dioxus::group::GroupStep;
    use kd_ui_dioxus::protected::{
        ConfirmButton, GroupLeave, leave_group, press_action, reconcile_popup,
    };
    use kd_ui_dioxus::state::{CLICK_GUARD, Clock};
    use std::time::{Duration, Instant};

    let t0 = Instant::now();
    let early = Duration::from_millis(100);
    let (mut fixture, _) = asking();
    let data = &mut fixture.data.protected;
    let mut ui = pods_ui();
    ui.clock = Clock::Fixed(t0);
    assert_eq!(press_action(&mut ui, data), None, "not stamped yet");
    reconcile_popup(&mut ui.protected, data, t0);
    assert_eq!(ui.protected.popup.focus, Some(ConfirmButton::Cancel));
    ui.clock = Clock::Fixed(t0 + early);
    assert_eq!(press_action(&mut ui, data), None, "the guard");
    // "Annuler" and Escape cancel before anything is sent.
    for escape in [true, false] {
        assert_eq!(
            leave_group(&mut ui.clone(), data, escape),
            GroupLeave::Cancel(Command::CancelGroupAction)
        );
    }
    let t1 = t0 + CLICK_GUARD;
    ui.clock = Clock::Fixed(t1);
    assert_eq!(
        press_action(&mut ui, data),
        Some(Command::ConfirmGroupAction { request: REQUEST })
    );
    assert_eq!(press_action(&mut ui, data), None, "sent once");
    // "Arrêter" comes under the pointer: a click waits for its guard, Escape does not.
    reconcile_popup(&mut ui.protected, data, t1);
    assert_eq!(ui.protected.popup.step, Some(GroupStep::Sending));
    assert_eq!(ui.protected.popup.focus, Some(ConfirmButton::Cancel));
    ui.clock = Clock::Fixed(t1 + early);
    assert_eq!(leave_group(&mut ui, data, false), GroupLeave::Stay);
    let stop = GroupLeave::Stop(Command::StopGroupAction { request: REQUEST });
    assert_eq!(leave_group(&mut ui, data, true), stop);
    assert_eq!(leave_group(&mut ui, data, true), GroupLeave::Stay, "once");
    // The result just came: neither a click nor Escape closes it at once.
    let refused = vec![forbidden(vec![checked_pods().remove(0)])];
    data.group.report = Some(std::sync::Arc::new(report(
        refused,
        Vec::new(),
        GroupEnd::Done,
    )));
    let t2 = t1 + CLICK_GUARD;
    ui.clock = Clock::Fixed(t2);
    reconcile_popup(&mut ui.protected, data, t2);
    for escape in [true, false] {
        assert_eq!(leave_group(&mut ui, data, escape), GroupLeave::Stay);
    }
    ui.clock = Clock::Fixed(t2 + CLICK_GUARD);
    assert_eq!(leave_group(&mut ui, data, false), GroupLeave::Close);
    assert_eq!(press_action(&mut ui, data), None, "nothing more to send");
}

/// The styles keep the room the keys count with, and dim the action of a popup that was
/// sent.
#[test]
fn the_styles_keep_the_room_of_the_bar_and_dim_a_sent_action() {
    use kd_tokens::room::size;
    let lists = include_str!("../../assets/lists.css");
    let room = "padding-bottom: calc(var(--r-size-selection-bar) + 2 * var(--r-size-md))";
    assert!(lists.contains(room), "the room after the last row");
    assert_eq!(
        f64::from(size::SELECTION_BAR + 2.0 * size::MD),
        kd_ui_dioxus::table::SELECTION_ROOM
    );
    let overlays = include_str!("../../assets/overlays.css");
    let danger = overlays
        .find(".dialog .btn.danger {")
        .expect("the danger button");
    let disabled = overlays
        .find(".dialog .btn.danger:disabled")
        .expect("dimmed once sent");
    assert!(danger < disabled, "the later rule wins");
}

/// Every page in the longest languages, by night and in the smallest window.
#[test]
fn every_page_is_drawn_in_every_shape() {
    for (name, page) in PAGES {
        for (suffix, locale, window, light) in [
            ("", Locale::Fr, WINDOW, Light::Day),
            ("-night", Locale::Fr, WINDOW, Light::Night),
            ("-small", Locale::Fr, SMALL, Light::Day),
            ("-small-night", Locale::Fr, SMALL, Light::Night),
            ("-de", Locale::De, WINDOW, Light::Day),
            ("-en", Locale::En, SMALL, Light::Day),
            ("-es", Locale::Es, SMALL, Light::Day),
            ("-pt", Locale::Pt, SMALL, Light::Day),
        ] {
            let (fixture, mut ui) = page();
            ui.window = window;
            ui.light.system = light;
            let html = render_in(&format!("{name}{suffix}"), fixture, ui, locale);
            assert!(
                !html.contains("group."),
                "{name}{suffix}: a key is on screen"
            );
        }
    }
}
