//! Headless renders (dioxus-ssr) of the detail drawer and its logs: the drawer beside
//! the list (docked from 1 280 px, over it below, the whole panel when wide), each tab,
//! each log state, the search, the "Reprendre ↓ (n)" pill, the window of 10 000 lines,
//! and cluster text drawn as text.

use std::sync::Arc;

use dioxus::prelude::*;
use kd_api::codes::param;
use kd_api::detail::{
    ConditionState, ConditionView, ContainerRole, DetailPresence, DetailSummary, DetailTab,
    DetailView, EventsRead, KeyList, LogLine, LogPods, LogPodsChange, LogState, WorkloadContainer,
    WorkloadPod, WorkloadPods,
};
use kd_api::resources::{
    CellValue, ColumnDef, ColumnType, GenericRow, KindCategory, KindList, KindView, ResourceId,
    ResourceKind, SummaryField,
};
use kd_api::rows::Severity;
use kd_api::{Code, Kind, ObjectKey, Params};
use kd_catalog::Catalog;
use kd_shell::palette::{PaletteCell, PaletteEntry, PaletteIndex};
use kd_tokens::room::Light;
use kd_ui_dioxus::clipboard;
use kd_ui_dioxus::fixture::fleet::dump_page;
use kd_ui_dioxus::fixture::{
    self, DETAIL_APP_CONTAINER, DETAIL_BACKOFF_MESSAGE, detail_fixture, detail_pod, detail_ui,
    external_secret_detail, log_lines, pod_detail, secret_detail, store_detail, with_logs,
};
use kd_ui_dioxus::logs::OVERSCAN_LINES;
use kd_ui_dioxus::source::{Fixture, Source, YamlAnswer};
use kd_ui_dioxus::state::{DEFAULT_LOG_VIEWPORT_HEIGHT, Region, UiState};
use kd_ui_dioxus::ui::{App, AppContext};

/// Renders the app once, headless, on `fixture` with `ui` as the start state.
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

/// `text` as the renderer escapes it in a text node (askama: `< > & ' "`).
fn esc(text: &str) -> String {
    text.replace('&', "&#38;")
        .replace('<', "&#60;")
        .replace('>', "&#62;")
        .replace('\'', "&#39;")
        .replace('"', "&#34;")
}

fn count(html: &str, needle: &str) -> usize {
    html.matches(needle).count()
}

/// The log lines rendered (each a `.ll` row, its level class after it).
fn rendered_lines(html: &str) -> usize {
    count(html, "class=\"ll ")
}

/// Renders the Logs tab of the fixture Pod with this state and these lines.
fn logs_page(state: LogState, lines: Vec<LogLine>, change: impl FnOnce(&mut UiState)) -> String {
    let fixture = detail_fixture(pod_detail());
    with_logs(&fixture, state, lines);
    let mut ui = detail_ui(detail_pod(), DetailTab::Logs);
    change(&mut ui);
    render(fixture, ui)
}

/// A command to copy, in the element `id`: in mono, with its button on the same piece of line.
fn command_of(id: &str, command: &str) -> String {
    format!(
        "<span class=\"can-i\"><code id=\"{id}\" class=\"mono selectable\">{command}</code>\
         <button class=\"btn small\" type=\"button\">Copier la commande</button></span>"
    )
}

fn params(pairs: &[(&str, &str)]) -> Params {
    let mut params = Params::new();
    for (name, value) in pairs {
        params.insert((*name).to_string(), (*value).to_string());
    }
    params
}

#[test]
fn a_detail_stands_in_the_place_of_the_list_with_its_header_its_actions_and_its_tabs() {
    let mut ui = detail_ui(detail_pod(), DetailTab::Overview);
    ui.screen = kd_ui_dioxus::state::Screen::Pods;
    let html = render(detail_fixture(pod_detail()), ui);
    assert!(html.contains("aria-label=\"Détail\""));
    assert!(!html.contains("role=\"grid\""), "the list is not drawn");
    assert!(
        html.contains("<h1>Pods</h1>"),
        "the main bar stays the list's"
    );
    // One line: the way back, the name, then the actions (Logs l, Shell s, "Redirection de
    // port… ⇧F", "Supprimer… ⌘⌫", "⋯"); the namespace of the facts leads to the list on it.
    assert!(html.contains(">payments</button>"));
    let name = format!(
        "id=\"detail-name\" title=\"{0}\">{0}</h2>",
        fixture::DETAIL_POD
    );
    let mut last = 0;
    for part in [
        "title=\"Retour (esc)\" aria-label=\"Retour\"",
        name.as_str(),
        ">Logs<span class=\"kbd\">l</span>",
        "class=\"kbd\">s</span>",
        ">Redirection de port…<span class=\"kbd\">⇧F</span>",
        ">Supprimer…<span class=\"kbd\">⌘⌫</span>",
        "aria-label=\"Plus d&#39;actions\"",
    ] {
        let at = html[last..]
            .find(part)
            .unwrap_or_else(|| panic!("{part} missing or out of order"));
        last += at;
    }
    // The facts: the status with the restarts first, then the others.
    let status = html
        .find(">CrashLoopBackOff · 4 redémarrages<")
        .expect("the status");
    assert!(status < html.find(">payments</button>").expect("the namespace"));
    assert!(html.contains(">1/2<"));
    assert!(html.contains(">4 redémarrages<"));
    // A live source shows no freshness badge.
    assert!(!html.contains("pbadge done fresh"));
    // The tabs of a Pod, in order, Overview selected; Why has its red dot (the Pod
    // fails), Events its count.
    let mut last = 0;
    for tab in [
        "Vue d&#39;ensemble</button>",
        "Pourquoi<i class=\"wdot\"",
        "Événements<span class=\"c\">2</span></button>",
        "Logs</button>",
        "YAML</button>",
    ] {
        let at = html[last..]
            .find(&format!(">{tab}"))
            .unwrap_or_else(|| panic!("tab {tab} missing or out of order"));
        last += at;
    }
    assert!(html.contains("class=\"utab on\" type=\"button\" role=\"tab\" aria-selected=\"true\""));
    assert!(
        html.contains("aria-label=\"En échec\""),
        "the dot says why it is there"
    );
    // Two columns: the related objects, the properties and the labels at the right.
    assert!(html.contains("class=\"ov\""));
    assert!(html.contains("class=\"ov-side\""));
}

/// In a small window the page has one column, and a long name is cut once, in its middle,
/// whole in its tooltip.
#[test]
fn a_small_window_has_one_column_and_cuts_the_name_in_its_middle() {
    let long = "ingest-worker-eu-west-1-shard-07-5d8f7c9b6-q2w9x-with-a-long-tail-7f9c4d-m4q7r";
    let page = |width: f64| {
        let mut key = detail_pod();
        key.name = long.to_string();
        let mut detail = pod_detail();
        detail.key = key.clone();
        let mut ui = detail_ui(key, DetailTab::Overview);
        ui.window.width = width;
        // The rail of a small window leaves two columns: here the sidebar was kept open.
        ui.fold = kd_ui_dioxus::frame::SidebarFold::Open;
        render(detail_fixture(detail), ui)
    };
    assert!(page(1440.0).contains("class=\"ov\""));
    let html = page(1100.0);
    assert!(html.contains("class=\"ov one\""));
    let title = format!("id=\"detail-name\" title=\"{long}\">");
    let shown = &html[html.find(&title).expect("the name") + title.len()..];
    let shown = &shown[..shown.find('<').expect("its end")];
    assert_eq!(shown.matches('…').count(), 1, "{shown}");
    assert!(
        shown.starts_with("ingest-") && shown.ends_with("m4q7r"),
        "{shown}"
    );
    // Where the webview copies, "Copy name" copies the whole one.
    let source = format!(">{long}</span>");
    assert_eq!(html.contains(&source), clipboard::COPIES_IN_WEBVIEW);
}

#[test]
fn the_pod_summary_shows_conditions_and_every_container() {
    let html = render(
        detail_fixture(pod_detail()),
        detail_ui(detail_pod(), DetailTab::Overview),
    );
    for text in [
        ">Phase<",
        ">Running<",
        "Node <b>ip-10-0-3-17.eu-west-1.compute.internal</b>",
        ">Conditions<",
        ">Initialized<",
        ">ContainersNotReady<",
        ">Conteneurs<",
        ">migrate<",
        ">init<",
        ">envoy<",
        ">sidecar<",
        ">app<",
        ">CrashLoopBackOff<",
        ">en attente<",
        ">terminé<",
        ">en cours<",
        // The images, in mono.
        ">registry.example.io/payments/api:2.14.3<",
        DETAIL_BACKOFF_MESSAGE,
        "Dernier arrêt",
        ">app=api<",
        // The related objects: the owner, the referenced Secret and its ExternalSecret,
        // the ConfigMap, the ServiceAccount and the Node.
        ">Liés<",
        ">ReplicaSet<",
        ">api-7d9f8c6b5<",
        ">Secret<",
        ">ExternalSecret<",
        ">db-credentials<",
        ">ConfigMap<",
        ">api-config<",
        ">ServiceAccount<",
        ">Node<",
        // The latest events, "Tous 2" opening the Events tab.
        ">Derniers événements<",
        ">BackOff<",
    ] {
        assert!(html.contains(text), "{text} missing");
    }
    // A related object the app knows the kind of is a link to its detail.
    assert!(html.contains("class=\"rlink\" href=\"#\" title=\"Ouvrir Secret db-credentials\""));
    // The meta line ends with the age.
    assert!(html.contains("Créé il y a"));
}

#[test]
fn the_other_kinds_have_their_own_summary() {
    let external_secret = external_secret_detail();
    let key = external_secret.key.clone();
    let html = render(
        detail_fixture(external_secret),
        detail_ui(key, DetailTab::Overview),
    );
    assert!(html.contains(">ExternalSecret<"));
    assert!(html.contains(">En échec<"));
    assert!(html.contains(">SecretStore vault-backend<"));
    // It never synced: these are the keys it asks for.
    assert!(html.contains(">Clés demandées<") && !html.contains("Clés écrites"));
    assert!(html.contains(">toutes les 1h<"));
    assert!(html.contains(">username<") && html.contains(">password<"));
    assert!(html.contains("avec template (corps non lu)"));
    // Its related objects: the store, the Secret it writes, the Pods that use it.
    assert!(html.contains("title=\"Ouvrir SecretStore vault-backend\""));
    assert!(html.contains("title=\"Ouvrir Secret db-credentials\""));
    assert!(html.contains(&format!("title=\"Ouvrir Pod {}\"", fixture::DETAIL_POD)));
    // A cached source shows its freshness badge.
    assert!(html.contains("pbadge done fresh"));
    assert!(html.contains("cache"));
    // An ExternalSecret has a Why tab (its red dot: it fails) and no Logs tab.
    assert!(html.contains(">Pourquoi<i class=\"wdot\""));
    assert!(!html.contains(">Logs</button>"));

    let store = store_detail();
    let key = store.key.clone();
    let html = render(detail_fixture(store), detail_ui(key, DetailTab::Overview));
    assert!(html.contains(">Provider<") && html.contains(">vault<"));
    assert!(html.contains(">Pas prêt<") && !html.contains("Ready · "));
    assert!(!html.contains(">Pourquoi"));
    // The ExternalSecrets that read from it, 12 at most.
    assert!(html.contains("title=\"Ouvrir ExternalSecret db-credentials\""));
    assert_eq!(html.matches("title=\"Ouvrir ExternalSecret ").count(), 12);
    assert!(html.contains("13 de plus"));
    // A ClusterSecretStore has no namespace: each one says its own.
    let mut whole = store_detail();
    whole.key = ObjectKey::cluster(Kind::ClusterSecretStore, "vault-backend");
    let key = whole.key.clone();
    let html = render(detail_fixture(whole), detail_ui(key, DetailTab::Overview));
    let named = format!("{}/db-credentials", fixture::DETAIL_NAMESPACE);
    assert!(html.contains(&named), "{named}");

    let known = secret_detail(KeyList::Known(vec!["password".into(), "username".into()]));
    let key = known.key.clone();
    let html = render(
        detail_fixture(known),
        detail_ui(key.clone(), DetailTab::Overview),
    );
    assert!(html.contains(">Clés<"));
    assert!(html.contains("class=\"chip-mono\">password<"));
    assert!(!html.contains(">Logs</button>"));
    let unknown = secret_detail(KeyList::Unknown);
    let html = render(detail_fixture(unknown), detail_ui(key, DetailTab::Overview));
    assert!(html.contains(">Noms des clés non lus<"));
}

/// The page of an object of a generic kind, its fields as the host reads them.
fn generic_page(plural: &str, group: &str, name: &str, fields: &[(&str, &str)]) -> String {
    let id = ResourceId::of(group, plural);
    let key = ObjectKey::namespaced(Kind::Resource(id), "payments", "api");
    let fields = fields
        .iter()
        .map(|(label, value)| SummaryField {
            label: (*label).to_string(),
            value: (*value).to_string(),
        })
        .collect();
    let mut detail = fixture::resource_detail(key.clone(), fields, None);
    if let DetailSummary::Resource(summary) = &mut detail.summary {
        summary.kind_name = name.to_string();
    }
    let mut fixture = detail_fixture(detail);
    fixture.kinds = Arc::new(KindList {
        kinds: vec![generic_kind(group, plural, name)],
        ..KindList::default()
    });
    render(fixture, detail_ui(key, DetailTab::Overview))
}

/// A ServiceAccount of a binding opens from its name, a link the keyboard reaches; a subject
/// the app cannot open is plain text.
#[test]
fn a_subject_of_a_binding_that_opens_is_a_link() {
    use kd_api::resources::{RelatedObject, RelationKind};
    let binding = ResourceId::of("rbac.authorization.k8s.io", "rolebindings");
    let key = ObjectKey::namespaced(Kind::Resource(binding), "payments", "deployers");
    let subject = |value: &str| SummaryField {
        label: "kinds.field.rbac_subject".to_string(),
        value: value.to_string(),
    };
    let subjects = vec![
        subject("ServiceAccount | payments | ci"),
        subject("Group |  | developers"),
    ];
    let mut detail = fixture::resource_detail(key.clone(), subjects, None);
    if let DetailSummary::Resource(summary) = &mut detail.summary {
        let accounts = Kind::Resource(ResourceId::of("", "serviceaccounts"));
        summary.relations = vec![RelatedObject {
            relation: RelationKind::Related,
            label: None,
            kind_name: "ServiceAccount".to_string(),
            namespace: Some("payments".to_string()),
            name: "ci".to_string(),
            key: Some(ObjectKey::namespaced(accounts, "payments", "ci")),
        }];
    }
    let mut fixture = detail_fixture(detail);
    fixture.kinds = Arc::new(KindList {
        kinds: vec![ResourceKind {
            category: KindCategory::Access,
            ..generic_kind("rbac.authorization.k8s.io", "rolebindings", "RoleBinding")
        }],
        ..KindList::default()
    });
    let html = render(fixture, detail_ui(key, DetailTab::Overview));
    let table = html.split_once("class=\"rules\"").expect("the subjects").1;
    let table = table.split_once("</table>").expect("its end").0;
    let link = table.split_once("<a ").expect("a link").1;
    let link = link.split_once("</a>").expect("its end").0;
    assert!(link.contains("href=\"#\""), "{link}");
    assert!(
        link.contains("title=\"Ouvrir ServiceAccount ci\""),
        "{link}"
    );
    assert!(link.ends_with(">ci"), "{link}");
    assert_eq!(count(table, "<a "), 1, "{table}");
    assert!(table.contains("<td>developers</td>"), "{table}");
}

/// The list of the kind `id`, open, with the row of `key` alone.
fn table_of(id: ResourceId, columns: &[&str], key: &ObjectKey, cells: &[&str]) -> KindView {
    let column = |name: &&str| ColumnDef {
        name: (*name).to_string(),
        column_type: ColumnType::String,
        format: String::new(),
        priority: 0,
    };
    let mut table = KindView::closed();
    table.kind = Some(id);
    table.columns = columns.iter().map(column).collect();
    table.primary_columns = columns.len();
    table.table.rows.push_back_mut(GenericRow {
        key: key.clone(),
        uid: None,
        resource_version: None,
        cells: (cells.iter())
            .map(|text| CellValue::Text((*text).to_string()))
            .collect(),
        primary_cells: u16::try_from(cells.len()).expect("a few cells"),
        created_at: None,
        deleting_at: None,
        severity: Severity::Unknown,
        marks: Default::default(),
        labels: Vec::new(),
        owners: Vec::new(),
        volume: None,
        meters: Default::default(),
        deleted: false,
    });
    table
}

fn generic_kind(group: &str, plural: &str, name: &str) -> ResourceKind {
    let id = ResourceId::of(group, plural);
    ResourceKind {
        id,
        kind: Kind::Resource(id),
        name: name.to_string(),
        group: group.to_string(),
        version: "v1".to_string(),
        plural: plural.to_string(),
        namespaced: name != "Node",
        can_list: true,
        can_watch: true,
        category: KindCategory::Workloads,
        dedicated_page: false,
    }
}

#[test]
fn the_pods_of_a_workload_agree_with_their_number() {
    let page = |ready: &str, desired: &str| {
        let fields = [
            ("kinds.field.desired", desired),
            ("kinds.field.ready", ready),
        ];
        generic_page("deployments", "apps", "Deployment", &fields)
    };
    let one = page("1", "1");
    assert!(one.contains(">1 Pod prêt sur 1<"), "{one}");
    assert!(page("2", "3").contains(">2 Pods prêts sur 3<"));
    assert!(page("0", "1").contains(">0 Pod prêt sur 1<"));
}

#[test]
fn the_endpoints_of_a_service_agree_with_their_number() {
    use kd_api::detail::DetailSummary;
    use kd_api::resources::{RelatedObject, RelationKind};

    let key = ObjectKey::namespaced(
        Kind::Resource(ResourceId::of("", "services")),
        "payments",
        "api",
    );
    let page = |ready: usize, total: usize| {
        let selector = SummaryField {
            label: "kinds.field.service_selector".to_string(),
            value: "app=api".to_string(),
        };
        let mut detail = fixture::resource_detail(key.clone(), vec![selector], None);
        if let DetailSummary::Resource(summary) = &mut detail.summary {
            summary.kind_name = "Service".to_string();
            summary.relations = (0..total)
                .map(|index| {
                    let state = if index < ready { "ready" } else { "not_ready" };
                    RelatedObject {
                        relation: RelationKind::Related,
                        label: Some(format!("kinds.relation.selected_pod_{state}")),
                        kind_name: "Pod".to_string(),
                        namespace: Some("payments".to_string()),
                        name: format!("api-{index}"),
                        key: None,
                    }
                })
                .collect();
        }
        let mut fixture = detail_fixture(detail);
        fixture.kinds = Arc::new(KindList {
            kinds: vec![ResourceKind {
                category: KindCategory::Network,
                ..generic_kind("", "services", "Service")
            }],
            ..KindList::default()
        });
        render(fixture, detail_ui(key.clone(), DetailTab::Overview)).replace('\u{a0}', " ")
    };
    assert!(page(1, 3).contains(">Endpoints : 1 prêt sur 3<"));
    assert!(page(2, 3).contains(">Endpoints : 2 prêts sur 3<"));
}

/// A flag reads as the state of a condition, and a time as every other time of the page.
#[test]
fn a_fact_is_in_the_words_and_the_time_of_the_app() {
    let suspend = |value| {
        let fields = [("kinds.field.suspend", value)];
        generic_page("cronjobs", "batch", "CronJob", &fields)
    };
    let flag = |label: &str, value: &str| format!("<dt>{label}</dt><dd class=\"\">{value}</dd>");
    let suspended = suspend("true");
    assert!(suspended.contains(&flag("Suspendu", "oui")), "{suspended}");
    assert!(suspend("false").contains(&flag("Suspendu", "non")));
    let paused = [("kinds.field.paused", "true")];
    let held = generic_page("deployments", "apps", "Deployment", &paused);
    assert!(held.contains(&flag("En pause", "oui")));
    let started = [("kinds.field.started_at", "2026-11-13 18:31:29 UTC")];
    let job = generic_page("jobs", "batch", "Job", &started);
    let since = "<dt>Démarré</dt><dd class=\"mono\">13/11 18:31</dd>";
    assert!(job.contains(since), "{job}");
    // A time of today has no date for a label to announce.
    let started = [("kinds.field.started_at", "2026-11-14 02:17:04 UTC")];
    let job = generic_page("jobs", "batch", "Job", &started);
    let since = "<dt>Démarré</dt><dd class=\"mono\">02:17</dd>";
    assert!(job.contains(since), "{job}");
    assert!(!job.contains(" UTC"));
    // Any other value stays as it is in the object.
    let schedule = [("kinds.field.schedule", "0 3 * * *")];
    let nightly = generic_page("cronjobs", "batch", "CronJob", &schedule);
    assert!(nightly.contains("<dd class=\"mono\">0 3 * * *</dd>"));
}

/// What a Node has is written as everywhere else in the app: "15,6 Gi", never "16 Gi" beside it.
#[test]
fn a_node_says_its_cpu_and_its_memory_as_the_charts_do() {
    let page = |cpu: &str, memory: &str| {
        let fields = [
            ("kinds.field.node_cpu", cpu),
            ("kinds.field.node_memory", memory),
        ];
        generic_page("nodes", "", "Node", &fields).replace('\u{a0}', " ")
    };
    let html = page("940m / 4000m", "15360Mi / 15983Mi");
    assert!(html.contains(">940m / 4</dd>"), "{html}");
    assert!(html.contains(">15 Gi / 15,6 Gi</dd>"), "{html}");
    // A Node that says one of the two only.
    let html = page("4000m", "15983Mi");
    assert!(html.contains(">4</dd>"), "{html}");
    assert!(html.contains(">15,6 Gi</dd>"), "{html}");
    // What the app cannot read stays as the cluster writes it.
    assert!(page("4 / 4", "lots / 16Gi").contains(">lots / 16Gi</dd>"));
}

/// The badge of an object that is not ready is the same whether its list was opened or not.
#[test]
fn an_object_that_is_not_ready_has_one_word_for_it() {
    let id = ResourceId::of("keda.sh", "scaledobjects");
    let key = ObjectKey::namespaced(Kind::Resource(id), "payments", "queue");
    let mut detail = fixture::resource_detail(key.clone(), Vec::new(), None);
    if let DetailSummary::Resource(summary) = &mut detail.summary {
        summary.kind_name = "ScaledObject".to_string();
        summary.severity = Severity::Failing;
        summary.conditions = vec![ConditionView {
            condition_type: "Ready".to_string(),
            status: ConditionState::False,
            reason: None,
            message: None,
            last_transition_at: None,
        }];
    }
    let table = table_of(id, &["Name", "Ready"], &key, &["queue", "False"]);
    for table in [KindView::closed(), table] {
        let mut fixture = detail_fixture(detail.clone());
        fixture.kinds = Arc::new(KindList {
            kinds: vec![generic_kind("keda.sh", "scaledobjects", "ScaledObject")],
            ..KindList::default()
        });
        let is_listed = table.kind.is_some();
        fixture.kind_view = Arc::new(table);
        let html = render(fixture, detail_ui(key.clone(), DetailTab::Overview));
        assert!(html.contains(">Pas prêt<"), "listed {is_listed}: {html}");
        assert!(!html.contains(">Ready · "), "listed {is_listed}");
    }
}

/// The badge of a Node is the Status of its list, in the tone of its row, whether that list was
/// opened or not.
#[test]
fn a_node_has_one_word_for_its_state() {
    let id = ResourceId::of("", "nodes");
    let key = ObjectKey::cluster(Kind::Resource(id), "worker-1");
    let cases = [
        ("Ready", ConditionState::True, Severity::Healthy, "ok"),
        (
            "Ready,SchedulingDisabled",
            ConditionState::True,
            Severity::Warning,
            "warn",
        ),
        ("NotReady", ConditionState::False, Severity::Failing, "bad"),
        (
            "NotReady",
            ConditionState::Unknown,
            Severity::Failing,
            "bad",
        ),
    ];
    for (status, ready, severity, tone) in cases {
        let field = SummaryField {
            label: "kinds.field.node_status".to_string(),
            value: status.to_string(),
        };
        let mut detail = fixture::resource_detail(key.clone(), vec![field], None);
        if let DetailSummary::Resource(summary) = &mut detail.summary {
            summary.kind_name = "Node".to_string();
            summary.conditions = vec![ConditionView {
                condition_type: "Ready".to_string(),
                status: ready,
                reason: None,
                message: None,
                last_transition_at: None,
            }];
        }
        let mut table = table_of(id, &["Name", "Status"], &key, &["worker-1", status]);
        let mut row = table.table.rows[0].clone();
        row.severity = severity;
        table.table.rows.set_mut(0, row);
        for table in [KindView::closed(), table] {
            let mut fixture = detail_fixture(detail.clone());
            fixture.kinds = Arc::new(KindList {
                kinds: vec![generic_kind("", "nodes", "Node")],
                ..KindList::default()
            });
            let is_listed = table.kind.is_some();
            fixture.kind_view = Arc::new(table);
            let html = render(fixture, detail_ui(key.clone(), DetailTab::Overview));
            let badge = format!("<span class=\"pbadge {tone}\"><i></i>{status}</span>");
            assert!(html.contains(&badge), "listed {is_listed}: {html}");
        }
    }
}

/// A CertificateRequest that waits is to check and one that is denied failed, whether their list
/// was opened or not.
#[test]
fn a_request_that_waits_is_not_one_that_failed() {
    let id = ResourceId::of("cert-manager.io", "certificaterequests");
    let key = ObjectKey::namespaced(Kind::Resource(id), "payments", "later-1");
    for (severity, tone) in [(Severity::Warning, "warn"), (Severity::Failing, "bad")] {
        let mut detail = fixture::resource_detail(key.clone(), Vec::new(), None);
        if let DetailSummary::Resource(summary) = &mut detail.summary {
            summary.kind_name = "CertificateRequest".to_string();
            summary.severity = severity;
            summary.conditions = vec![ConditionView {
                condition_type: "Ready".to_string(),
                status: ConditionState::False,
                reason: None,
                message: None,
                last_transition_at: None,
            }];
        }
        let mut table = table_of(id, &["Name", "Ready"], &key, &["later-1", "False"]);
        let mut row = table.table.rows[0].clone();
        row.severity = severity;
        table.table.rows.set_mut(0, row);
        for table in [KindView::closed(), table] {
            let mut fixture = detail_fixture(detail.clone());
            fixture.kinds = Arc::new(KindList {
                kinds: vec![generic_kind(
                    "cert-manager.io",
                    "certificaterequests",
                    "CertificateRequest",
                )],
                ..KindList::default()
            });
            let is_listed = table.kind.is_some();
            fixture.kind_view = Arc::new(table);
            let html = render(fixture, detail_ui(key.clone(), DetailTab::Overview));
            let badge = format!("<span class=\"pbadge {tone}\"><i></i>Pas prêt</span>");
            assert!(html.contains(&badge), "listed {is_listed}: {html}");
        }
    }
}

/// The state of a linked object is in the words of its own page, whatever the index of the host
/// holds.
#[test]
fn a_linked_object_has_the_word_of_its_page() {
    use kd_api::resources::{RelatedObject, RelationKind};

    let requests = ResourceId::of("cert-manager.io", "certificaterequests");
    let request = ObjectKey::namespaced(Kind::Resource(requests), "payments", "later-1");
    let certificates = ResourceId::of("cert-manager.io", "certificates");
    let key = ObjectKey::namespaced(Kind::Resource(certificates), "payments", "later");
    let page = |state: &str| {
        let mut detail = fixture::resource_detail(key.clone(), Vec::new(), None);
        if let DetailSummary::Resource(summary) = &mut detail.summary {
            summary.kind_name = "Certificate".to_string();
            summary.relations = vec![RelatedObject {
                relation: RelationKind::Child,
                label: None,
                kind_name: "CertificateRequest".to_string(),
                namespace: Some("payments".to_string()),
                name: "later-1".to_string(),
                key: Some(request.clone()),
            }];
        }
        let mut fixture = detail_fixture(detail);
        let kind = |plural, name| generic_kind("cert-manager.io", plural, name);
        fixture.kinds = Arc::new(KindList {
            kinds: vec![
                kind("certificates", "Certificate"),
                kind("certificaterequests", "CertificateRequest"),
            ],
            ..KindList::default()
        });
        fixture.palette = PaletteCell::with_index(PaletteIndex {
            revision: 1,
            entries: vec![PaletteEntry::new(
                request.clone(),
                state.to_string(),
                Severity::Warning,
            )],
        });
        let html = render(fixture, detail_ui(key.clone(), DetailTab::Overview));
        let at = html.find(">later-1<").expect("the request");
        html[at..].to_string()
    };
    for (state, word) in [
        ("Ready=False", "Pas prêt"),
        ("Ready=True", "Prêt"),
        ("2/3", "2/3"),
    ] {
        let html = page(state);
        assert!(html.contains(&format!(">{word}<")), "{state}: {html}");
        assert!(!html.contains("Ready="), "{state}");
    }
}

/// A claim without a volume says what the cluster says of it: a class that does not exist, or
/// one that waits for a Pod, when none mounts the claim.
#[test]
fn a_claim_without_a_volume_says_why() {
    use kd_api::OverviewRange;
    use kd_api::detail::{DetailEvent, DetailEventType};

    let page = |events: &[(&str, &str)], is_mounted: bool| {
        let name = "data-postgres-0";
        let day = OverviewRange::default();
        let (mut fixture, ui) = fixture::volume_usage::claim("payments", name, day);
        let detail = fixture.data.detail.as_mut().expect("the claim");
        let event = |(reason, message): &(&str, &str)| DetailEvent {
            event_type: DetailEventType::Normal,
            reason: Some((*reason).to_string()),
            message: Some((*message).to_string()),
            count: 1,
            first_at: None,
            last_at: Some(fixture::NOW),
        };
        detail.events = events.iter().map(event).collect();
        if let DetailSummary::Resource(summary) = &mut detail.summary {
            let phase = &mut summary.fields[0];
            assert_eq!(phase.label, "kinds.field.volume_phase");
            phase.value = "Pending".to_string();
            assert!(!summary.relations.is_empty(), "a Pod mounts it");
            if !is_mounted {
                summary.relations.clear();
            }
        }
        let html = render(fixture, ui).replace('\u{a0}', " ");
        let at = html.find("<h3>Utilisation</h3>").expect("the section");
        let end = html[at..].find("</section>").expect("its end");
        html[at..at + end].to_string()
    };
    let waits = "En attente : aucun volume n&#39;est encore lié.<";
    let no_class = "La StorageClass gp3 n&#39;existe pas";
    let first_pod = "WaitForFirstConsumer";
    let missing = (
        "ProvisioningFailed",
        "storageclass.storage.k8s.io \"gp3\" not found",
    );
    let failed = ("ProvisioningFailed", "rpc error: quota exceeded");
    let consumer = (
        "WaitForFirstConsumer",
        "waiting for first consumer to be created before binding",
    );
    for (events, is_mounted, says) in [
        (vec![missing], true, Some(no_class)),
        (vec![missing, consumer], false, Some(no_class)),
        // The class was created since.
        (vec![consumer, missing], false, Some(first_pod)),
        (vec![consumer], true, None),
        (vec![failed, consumer], false, None),
        (Vec::new(), false, None),
    ] {
        let part = page(&events, is_mounted);
        assert!(part.contains(waits), "{events:?}: {part}");
        for said in [no_class, first_pod] {
            assert_eq!(
                part.contains(said),
                says == Some(said),
                "{events:?}: {part}"
            );
        }
    }
}

/// The link of a name in a message names the kind of the object, as the links of "Liés" do.
#[test]
fn a_link_in_an_event_names_the_kind_of_its_object() {
    let nodes = Kind::Resource(ResourceId::of("", "nodes"));
    let node = ObjectKey::cluster(nodes, "kd-it-control-plane");
    let mut detail = pod_detail();
    detail.events[1].message = Some("Stopping on Node kd-it-control-plane".to_string());
    let mut fixture = detail_fixture(detail);
    fixture.kinds = Arc::new(KindList {
        kinds: vec![generic_kind("", "nodes", "Node")],
        ..KindList::default()
    });
    fixture.palette = PaletteCell::with_index(PaletteIndex {
        revision: 1,
        entries: vec![PaletteEntry::new(
            node,
            "Ready".to_string(),
            Severity::Healthy,
        )],
    });
    let html = render(fixture, detail_ui(detail_pod(), DetailTab::Events));
    assert!(
        html.contains("title=\"Ouvrir Node kd-it-control-plane\""),
        "{html}"
    );
    assert!(!html.contains("Ouvrir Resource"));
}

#[test]
fn a_missing_or_deleted_object_says_so() {
    let mut missing = pod_detail();
    missing.presence = DetailPresence::NotFound;
    let html = render(
        detail_fixture(missing),
        detail_ui(detail_pod(), DetailTab::Overview),
    );
    assert!(html.contains(&esc("Objet introuvable dans l'état courant")));

    let mut deleted = pod_detail();
    deleted.presence = DetailPresence::Deleted {
        at: fixture::NOW - 60_000,
    };
    let html = render(
        detail_fixture(deleted),
        detail_ui(detail_pod(), DetailTab::Overview),
    );
    assert!(html.contains("<aside class=\"drawer on-slab deleted\""));
    assert!(html.contains(&format!("{} supprimé à", fixture::DETAIL_POD)));
}

#[test]
fn a_late_detail_of_another_object_is_never_drawn() {
    let html = render(
        detail_fixture(external_secret_detail()),
        detail_ui(detail_pod(), DetailTab::Overview),
    );
    assert!(!html.contains(">SecretStore vault-backend<"));
    assert!(html.contains(&format!(
        "id=\"detail-name\" title=\"{0}\">{0}</h2>",
        fixture::DETAIL_POD
    )));
}

#[test]
fn the_events_tab_lists_events_newest_first() {
    let html = render(
        detail_fixture(pod_detail()),
        detail_ui(detail_pod(), DetailTab::Events),
    );
    let back_off = html.find(">BackOff<").expect("the BackOff event");
    let pulled = html.find(">Pulled<").expect("the Pulled event");
    assert!(back_off < pulled);
    // The type of an event names its icon; a warning has the warning icon.
    assert!(html.contains("aria-label=\"Avertissement\""));
    assert!(html.contains(">17 fois<"));
    assert!(html.contains("class=\"ev warning\""));
    assert!(html.contains("class=\"evs all\""));
    // A message cut on one line is whole in its tooltip.
    assert!(
        html.contains("class=\"em\" title=\"Back-off restarting failed container app in pod\"")
    );
}

/// A Pod that is evicted: `True` is the bad state of that condition, and its message says why.
#[test]
fn a_condition_of_a_pod_that_is_bad_when_true_is_red_with_its_message() {
    let mut detail = pod_detail();
    let DetailSummary::Pod(pod) = &mut detail.summary else {
        panic!("a Pod");
    };
    let said = |condition_type: &str, status: ConditionState, message: &str| ConditionView {
        condition_type: condition_type.to_string(),
        status,
        reason: None,
        message: Some(message.to_string()),
        last_transition_at: None,
    };
    pod.conditions = vec![
        said("DisruptionTarget", ConditionState::True, "evicting"),
        said("PodResizePending", ConditionState::False, "resized"),
        said("Ready", ConditionState::True, "serving"),
        said("Initialized", ConditionState::False, "waiting"),
    ];
    let html = render(
        detail_fixture(detail),
        detail_ui(detail_pod(), DetailTab::Overview),
    );
    for (condition, tone) in [
        ("DisruptionTarget", "crit"),
        ("PodResizePending", "ok"),
        ("Ready", "ok"),
        ("Initialized", "crit"),
    ] {
        let row = format!("<i class=\"d0 {tone}\" aria-hidden=\"true\"></i>{condition}<");
        assert!(html.contains(&row), "{condition}: {html}");
    }
    for (condition, message, shown) in [
        ("DisruptionTarget", "evicting", true),
        ("PodResizePending", "resized", false),
        ("Ready", "serving", false),
        ("Initialized", "waiting", true),
    ] {
        // Its tooltip has the type, which the column may cut, then the message.
        let title = format!("title=\"{condition}\n{message}\"");
        assert!(html.contains(&title), "{message}");
        let line = format!("class=\"cmsg\">{message}<");
        assert_eq!(html.contains(&line), shown, "{message}");
    }
}

/// A Node that has no room yet tries again by itself; one that can never hold the new size does
/// not. Both say why.
#[test]
fn a_resize_that_is_put_off_is_amber_and_one_that_cannot_be_is_red() {
    for (reason, tone) in [
        (Some("Deferred"), "warn"),
        (Some("Infeasible"), "crit"),
        (None, "crit"),
    ] {
        let mut detail = pod_detail();
        let DetailSummary::Pod(pod) = &mut detail.summary else {
            panic!("a Pod");
        };
        pod.conditions = vec![ConditionView {
            condition_type: "PodResizePending".to_string(),
            status: ConditionState::True,
            reason: reason.map(str::to_string),
            message: Some("not enough cpu".to_string()),
            last_transition_at: None,
        }];
        let html = render(
            detail_fixture(detail),
            detail_ui(detail_pod(), DetailTab::Overview),
        );
        let row = format!("<i class=\"d0 {tone}\" aria-hidden=\"true\"></i>PodResizePending<");
        assert!(html.contains(&row), "{reason:?}: {html}");
        assert!(
            html.contains("class=\"cmsg\">not enough cpu<"),
            "{reason:?}"
        );
    }
}

/// "None" is said of what was read, for a Pod as for any other kind. A read that failed says so,
/// over the events known before it.
#[test]
fn an_events_tab_says_none_only_once_they_were_read() {
    let tab = |mut detail: DetailView, read: EventsRead, known: usize| {
        detail.events_read = read;
        detail.events.truncate(known);
        let key = detail.key.clone();
        render(detail_fixture(detail), detail_ui(key, DetailTab::Events))
    };
    let failed = |code| EventsRead::Failed { code };
    let none = "Aucun événement";
    for detail in [
        pod_detail(),
        store_detail(),
        workload_detail(1),
        external_secret_detail(),
    ] {
        for (read, said) in [
            (EventsRead::Done, none),
            (
                EventsRead::NotYet,
                "Les événements n&#39;ont pas encore été lus",
            ),
            (
                failed(Code::RbacForbidden),
                "Impossible de lire les Events\u{a0}: accès refusé",
            ),
            (
                failed(Code::ReadFailed),
                "Impossible de lire les Events (read.failed)",
            ),
        ] {
            let html = tab(detail.clone(), read, 0);
            assert!(html.contains(&format!(">{said}<")), "{read:?}: {html}");
            assert_eq!(html.contains(&format!(">{none}<")), said == none);
            let again = usize::from(read == failed(Code::ReadFailed));
            assert_eq!(count(&html, ">Réessayer<"), again, "{read:?}");
        }
    }
    let html = tab(pod_detail(), failed(Code::ReadFailed), 1);
    let said = html.find(">Impossible de lire les Events (read.failed)<");
    let row = html.find("class=\"evs all\"");
    assert!(
        said.expect("why") < row.expect("the events known"),
        "{html}"
    );
    assert_eq!(count(&html, ">Réessayer<"), 1);
}

#[test]
fn the_relations_tab_draws_the_chain_of_the_object() {
    let chain = fixture::s1_pod_chain();
    let start = chain.start.clone();
    let mut detail = pod_detail();
    detail.key = start.clone();
    let mut fixture = detail_fixture(detail);
    fixture.data.chain = Some(Box::new(chain));
    let mut ui = detail_ui(start.clone(), DetailTab::Why);
    ui.chain.start = Some(start);
    ui.chain.request_sent = true;
    let html = render(fixture, ui);
    assert!(html.contains("class=\"chain inline\""));
    // The start, its two siblings folded: "Départ · +2 Pods".
    assert!(
        html.contains("class=\"tag start\">Départ · +2 Pods<"),
        "{html}"
    );
    // The tab is Why, with its dot (the chain has a cause).
    assert!(html.contains(">Pourquoi<i class=\"wdot\""));
    assert!(html.contains("Ouvrir le"));
    assert!(
        !html.contains("class=\"chain docked\""),
        "no panel next to it"
    );
}

/// The bar under the header says it on every tab: the chain does not say it again.
#[test]
fn the_why_tab_of_a_deleted_object_says_it_once() {
    let at = fixture::NOW - 60_000;
    let mut chain = fixture::s1_pod_chain();
    chain.outcome = kd_api::chain::ChainOutcome::StartDeleted { at };
    let start = chain.start.clone();
    let mut detail = pod_detail();
    detail.key = start.clone();
    detail.presence = DetailPresence::Deleted { at };
    let mut fixture = detail_fixture(detail);
    fixture.data.chain = Some(Box::new(chain));
    let mut ui = detail_ui(start.clone(), DetailTab::Why);
    ui.chain.start = Some(start.clone());
    ui.chain.request_sent = true;
    let html = render(fixture, ui);
    assert!(html.contains("class=\"trace deleted"), "{html}");
    let said = format!(">{} supprimé à ", start.name);
    assert_eq!(html.matches(&said).count(), 1, "{html}");
    assert!(html.contains("class=\"detail-deleted\""));
}

#[test]
fn the_yaml_tab_is_read_only_and_copies_its_own_element() {
    let mut fixture = detail_fixture(pod_detail());
    let html = render(
        detail_fixture(pod_detail()),
        detail_ui(detail_pod(), DetailTab::Yaml),
    );
    assert!(html.contains(">Chargement du YAML…<"));

    fixture.data.yaml = Some(std::sync::Arc::new(YamlAnswer::Ready {
        key: detail_pod(),
        text: kd_api::YamlText::new(
            "apiVersion: v1\nkind: Pod\nmetadata:\n  name: <script>alert(1)</script>\n".into(),
        ),
        metadata_only: false,
    }));
    let html = render(fixture, detail_ui(detail_pod(), DetailTab::Yaml));
    assert!(html.contains(">Lecture seule<"));
    assert!(html.contains(">Copier<"));
    assert!(html.contains("id=\"detail-yaml\""));
    assert!(html.contains("<span class=\"yk\">apiVersion:</span>"));
    assert!(html.contains(&esc("<script>alert(1)</script>")));
    assert!(!html.contains("<script>"));
    assert!(!html.contains("Metadata seulement"));

    let secret = secret_detail(KeyList::Unknown);
    let key = secret.key.clone();
    let mut fixture = detail_fixture(secret);
    fixture.data.yaml = Some(std::sync::Arc::new(YamlAnswer::Ready {
        key: key.clone(),
        text: kd_api::YamlText::new("apiVersion: v1\nkind: Secret\n".into()),
        metadata_only: true,
    }));
    let html = render(fixture, detail_ui(key.clone(), DetailTab::Yaml));
    assert!(html.contains("Metadata seulement"));
    assert!(html.contains("ce compte ne peut pas lire les valeurs de ce Secret (403)"));

    // A Secret read in full: its data (base64), no note.
    let mut fixture = detail_fixture(secret_detail(KeyList::Unknown));
    fixture.data.yaml = Some(std::sync::Arc::new(YamlAnswer::Ready {
        key: key.clone(),
        text: kd_api::YamlText::new(
            "apiVersion: v1\nkind: Secret\ndata:\n  password: a2Qtd2l0bmVzcw==\n".into(),
        ),
        metadata_only: false,
    }));
    let html = render(fixture, detail_ui(key.clone(), DetailTab::Yaml));
    assert!(html.contains("<span class=\"yk\">data:</span>"));
    assert!(html.contains("a2Qtd2l0bmVzcw=="));
    assert!(!html.contains("Metadata seulement"));

    let mut fixture = detail_fixture(secret_detail(KeyList::Unknown));
    fixture.data.yaml = Some(std::sync::Arc::new(YamlAnswer::Failed {
        key: key.clone(),
        code: Code::RbacForbidden,
        params: params(&[
            (param::VERB, "get"),
            (param::RESOURCE, "secrets"),
            (param::NAMESPACE, "payments"),
        ]),
    }));
    let html = render(fixture, detail_ui(key.clone(), DetailTab::Yaml));
    assert!(html.contains("detail-state failed"));
    assert!(html.contains("get secrets"));
    assert!(html.contains(">rbac.forbidden<"));
    assert!(!html.contains(">Copier la commande<"), "none is known");

    // The command that checks it is drawn as the one of the logs.
    let command = "kubectl auth can-i get secrets --namespace=payments --context=prod";
    let mut fixture = detail_fixture(secret_detail(KeyList::Unknown));
    fixture.data.yaml = Some(std::sync::Arc::new(YamlAnswer::Failed {
        key: key.clone(),
        code: Code::RbacForbidden,
        params: params(&[
            (param::VERB, "get"),
            (param::RESOURCE, "secrets"),
            (param::NAMESPACE, "payments"),
            (param::COMMAND, command),
        ]),
    }));
    let html = render(fixture, detail_ui(key, DetailTab::Yaml));
    assert!(html.contains(&command_of("kd-yaml-command", command)));
    assert_eq!(count(&html, "kubectl auth can-i"), 1, "said once");
    assert!(!html.contains("Vérifier les droits"));
    assert!(!html.contains(">Réessayer<"), "the right comes first");
}

/// Nothing asks again for a YAML or a log that failed: the sentence, what the cluster answered,
/// and the button that does, never "a new try by itself".
#[test]
fn what_is_read_once_and_failed_says_so_and_offers_to_try_again() {
    let key = detail_pod();
    let mut fixture = detail_fixture(pod_detail());
    fixture.data.yaml = Some(std::sync::Arc::new(YamlAnswer::Failed {
        key: key.clone(),
        code: Code::ReadFailed,
        params: params(&[
            (param::KIND, "Pod"),
            (param::NAMESPACE, "payments"),
            (param::NAME, "api-0"),
            (param::STATUS, "500"),
        ]),
    }));
    let yaml = render(fixture, detail_ui(key, DetailTab::Yaml));
    assert!(yaml.contains(">Échec de la lecture de Pod payments/api-0 (HTTP 500)<"));

    let logs = logs_page(
        LogState::Failed {
            code: Code::ReadFailed,
            params: params(&[
                (param::STATUS, "400"),
                (param::MESSAGE, "container <app> is not available"),
            ]),
        },
        Vec::new(),
        |_| {},
    );
    assert!(logs.contains(">Échec de la lecture (HTTP 400)<"));
    assert!(logs.contains(">container &#60;app&#62; is not available<"));
    for html in [yaml, logs] {
        assert_eq!(count(&html, ">Réessayer<"), 1);
        assert!(html.contains(">read.failed<"));
        assert!(!html.contains("surveillance"));
        assert!(!html.contains("Nouvelle tentative"));
    }
}

/// Whatever cut it, a YAML or a log is read once: the button for what may come at another try,
/// nothing that says it comes by itself. A right that misses or an object that is gone has none.
#[test]
fn what_may_be_read_at_another_try_has_its_button_and_no_promise() {
    let yaml = |code: Code| {
        let key = detail_pod();
        let mut fixture = detail_fixture(pod_detail());
        let params = Params::new();
        let failed = YamlAnswer::Failed {
            key: key.clone(),
            code,
            params,
        };
        fixture.data.yaml = Some(std::sync::Arc::new(failed));
        render(fixture, detail_ui(key, DetailTab::Yaml))
    };
    let log = |code: Code| {
        let params = Params::new();
        logs_page(LogState::Failed { code, params }, Vec::new(), |_| {})
    };
    for (code, again) in [
        (Code::ReadFailed, true),
        (Code::WatchUnreachable, true),
        (Code::WatchThrottled, true),
        (Code::AuthUnauthorized, true),
        (Code::DetailOffline, true),
        (Code::DetailNotFound, false),
        (Code::RbacForbidden, false),
        (Code::LogsNoPreviousContainer, false),
    ] {
        for html in [yaml(code), log(code)] {
            assert!(html.contains(&format!(">{code}<")), "{code}");
            let buttons = count(&html, ">Réessayer<");
            assert_eq!(buttons, usize::from(again), "{code}: {html}");
            for promise in ["Nouvelle tentative", "elles-mêmes"] {
                assert!(!html.contains(promise), "{code}: {promise}");
            }
        }
    }
}

/// What the API server says of a kubelet that does not answer is on the line of the cut.
#[test]
fn a_log_that_the_cluster_cut_says_its_sentence() {
    let html = logs_page(
        LogState::Cut {
            at: None,
            code: Code::ReadFailed,
            params: params(&[
                (param::STATUS, "500"),
                (param::MESSAGE, "remote error: <tls> internal error"),
            ]),
        },
        Vec::new(),
        |_| {},
    );
    assert!(html.contains(">Flux coupé<"), "{html}");
    let said = "class=\"selectable log-action\">remote error: &#60;tls&#62; internal error<";
    assert!(html.contains(said), "{html}");
    assert!(html.contains(">read.failed<"));
    assert_eq!(count(&html, ">Reprendre<"), 1);
    assert_eq!(count(&html, ">Réessayer<"), 0);
}

#[test]
fn the_logs_toolbar_marks_init_and_sidecar_containers() {
    let html = logs_page(LogState::Streaming, log_lines(10), |_| {});
    assert!(html.contains("title=\"Conteneur\""));
    assert!(html.contains(">migrate · init<"));
    assert!(html.contains(">envoy · sidecar<"));
    assert!(html.contains(&format!(">{DETAIL_APP_CONTAINER}<")));
    // "Previous run" is on (the app container restarted and waits); the run control
    // says it is the one pressed.
    assert!(html.contains("class=\"on\" type=\"button\" aria-pressed=\"true\">Précédente<"));
    assert!(html.contains("aria-pressed=\"false\">Actuelle<"));
    // The levels with their counts (every 7th of the 10 lines is an error).
    assert!(html.contains("aria-pressed=\"true\">Tous<"));
    assert!(html.contains("<i class=\"dot bad\"></i>Erreur<span class=\"n\">1</span>"));
    // The toggles show their state: Timestamps and Follow on, Wrap off; Paused off
    // (a click pauses). Timestamps, Wrap and Follow are compact (their icon, on a
    // wash while they are on), their label their tooltip and their accessible name.
    assert!(html.contains(
        "class=\"tog compact on\" type=\"button\" title=\"Horodatage\" aria-label=\"Horodatage\" aria-pressed=\"true\""
    ));
    assert!(html.contains(
        "class=\"tog compact on\" type=\"button\" title=\"Suivre\" aria-label=\"Suivre\" aria-pressed=\"true\""
    ));
    assert!(html.contains(
        "class=\"tog compact\" type=\"button\" title=\"Retour à la ligne\" aria-label=\"Retour à la ligne\" aria-pressed=\"false\""
    ));
    assert!(html.contains("title=\"Pause\""));
    assert!(html.contains(">En pause<"));
    assert!(html.contains("placeholder=\"Rechercher\""));
    // Times with seconds, before the text.
    assert!(html.contains("class=\"ts\""));
}

/// Counts of four digits and more read in short on the level control ("1,4k"), the
/// exact count in the tooltip: the toolbar keeps its room for the search.
#[test]
fn level_counts_of_four_digits_read_in_short_with_the_exact_count_in_the_tooltip() {
    let fixture = detail_fixture(pod_detail());
    with_logs(&fixture, LogState::Streaming, log_lines(10_000));
    let html = render(fixture, detail_ui(detail_pod(), DetailTab::Logs));
    let catalog = Catalog::french_utc();
    // 1 428 errors and 8 572 info lines; no warning.
    let errors = format!(
        "title=\"{} lignes\"><i class=\"dot bad\"></i>Erreur<span class=\"n\">1,4k</span>",
        catalog.count(1_428)
    );
    assert!(html.contains(&errors), "{html}");
    let info = format!(
        "title=\"{} lignes\">Info<span class=\"n\">8,5k</span>",
        catalog.count(8_572)
    );
    assert!(html.contains(&info));
    // Below a thousand: the count whole, no tooltip.
    assert!(html.contains(
        "aria-pressed=\"false\"><i class=\"dot warn\"></i>Avert.<span class=\"n\">0</span>"
    ));
}

/// Renders the Logs tab of the fixture Pod reading the current run of its app container
/// (not `--previous`), with this state, these lines and `dropped` lines lost.
fn current_run_page(state: LogState, lines: Vec<LogLine>, dropped: u64) -> String {
    let fixture = detail_fixture(pod_detail());
    let target = kd_ui_dioxus::logs::target(&detail_pod(), DETAIL_APP_CONTAINER, false);
    {
        let mut buffer = fixture.data.logs.write();
        buffer.apply_lines(1, &target, lines, dropped);
        buffer.apply_state(1, &target, state);
    }
    let mut ui = detail_ui(detail_pod(), DetailTab::Logs);
    if let Some(detail) = ui.detail.as_mut() {
        detail.logs.previous = false;
    }
    render(fixture, ui)
}

#[test]
fn every_log_state_has_its_line() {
    let cases: Vec<(LogState, &str)> = vec![
        (LogState::Connecting, "Connexion au flux…"),
        (
            LogState::WaitingToStart {
                reason: Some("ContainerCreating".into()),
            },
            "Le conteneur app n&#39;a pas encore démarré (ContainerCreating)",
        ),
        (
            LogState::Paused {
                last_at: Some(fixture::NOW),
            },
            "En pause · dernière ligne à",
        ),
        (
            LogState::Cut {
                at: Some(fixture::NOW),
                code: Code::WatchUnreachable,
                params: Params::new(),
            },
            "Flux coupé à",
        ),
    ];
    for (state, text) in cases {
        let html = logs_page(state.clone(), Vec::new(), |_| {});
        assert!(html.contains(text), "{state:?}: {text} missing");
        assert!(
            html.contains(&esc("Aucune ligne pour l'instant")),
            "{state:?}"
        );
    }
    // The current run that ended says so and offers "Reprendre".
    let ended = current_run_page(LogState::Ended, Vec::new(), 0);
    assert!(ended.contains("Flux terminé"));
    assert!(ended.contains(">Reprendre<"));
    // A live stream draws no state line (frame A6): Paused says it ("Pause" in its
    // tooltip, a click pauses), and Follow is on.
    let live = current_run_page(LogState::Streaming, log_lines(3), 0);
    assert!(!live.contains("class=\"log-state"), "no state line");
    assert!(!live.contains("En direct"));
    assert!(live.contains("title=\"Pause\""));
    assert!(live.contains("class=\"tog compact on\""));
    // ... unless lines were dropped: then the line says it is live and how many went.
    let dropped = current_run_page(LogState::Streaming, log_lines(3), 3);
    assert!(dropped.contains("log-state live"));
    assert!(dropped.contains("En direct"));
    assert!(dropped.contains("3 lignes plus anciennes retirées (tampon plein)"));
    // A previous run is always read to its end: once ended it has every line it will
    // get, so no line, no "Reprendre", and nothing to follow or pause.
    let finished = logs_page(LogState::Ended, log_lines(3), |_| {});
    assert!(!finished.contains("class=\"log-state"), "no state line");
    assert!(!finished.contains(">Reprendre<"));
    assert!(!finished.contains("title=\"Pause\""));
    assert!(finished.contains("class=\"tog compact\""));
    assert!(finished.contains("class=\"tog paused\""));
    // A cut stream offers "Reprendre", a paused one too, a live one "Pause".
    let cut = logs_page(
        LogState::Cut {
            at: None,
            code: Code::WatchUnreachable,
            params: Params::new(),
        },
        Vec::new(),
        |_| {},
    );
    assert!(cut.contains("class=\"btn small resume\""));
    assert!(cut.contains(">Reprendre<"));
    assert!(cut.contains("log-state warning"));
    let paused = logs_page(LogState::Paused { last_at: None }, Vec::new(), |_| {});
    // Paused: the toggle is on, and a click resumes ("Reprendre" in its tooltip).
    assert!(paused.contains("title=\"Reprendre\""));
    assert!(!paused.contains("title=\"Pause\""));
    // The Paused toggle is on while the stream is paused.
    assert!(paused.contains("class=\"tog on paused\""));
}

#[test]
fn a_refused_log_read_names_the_permission() {
    let html = logs_page(
        LogState::Failed {
            code: Code::RbacForbidden,
            params: params(&[
                (param::VERB, "get"),
                (param::RESOURCE, "pods/log"),
                (param::NAMESPACE, "payments"),
            ]),
        },
        Vec::new(),
        |_| {},
    );
    assert!(html.contains("log-state critical"));
    assert!(html.contains("get pods/log"));
    assert!(html.contains(">rbac.forbidden<"));
    assert!(!html.contains(&esc("Aucune ligne pour l'instant")));
    assert!(!html.contains(">Copier la commande<"), "none is known");

    // The command that checks it, alone in its element, with its button.
    let command = "kubectl auth can-i get pods --namespace=payments --context=prod \
                   --subresource=log";
    let html = logs_page(
        LogState::Failed {
            code: Code::RbacForbidden,
            params: params(&[
                (param::VERB, "get"),
                (param::RESOURCE, "pods/log"),
                (param::NAMESPACE, "payments"),
                (param::COMMAND, command),
            ]),
        },
        Vec::new(),
        |_| {},
    );
    assert!(html.contains(&command_of("kd-logs-command", command)));
    assert!(!html.contains(">Réessayer<"), "the right comes first");
    assert_eq!(count(&html, "kubectl auth can-i"), 1, "said once");

    let html = logs_page(
        LogState::Failed {
            code: Code::LogsNoPreviousContainer,
            params: params(&[(param::CONTAINER, DETAIL_APP_CONTAINER)]),
        },
        Vec::new(),
        |_| {},
    );
    assert!(html.contains("log-state critical"));
    assert!(html.to_lowercase().contains("précédent"));
    assert!(html.contains(">logs.no_previous_container<"));
}

#[test]
fn ten_thousand_lines_render_only_the_visible_window() {
    let html = logs_page(LogState::Streaming, log_lines(10_000), |_| {});
    let visible = (DEFAULT_LOG_VIEWPORT_HEIGHT / kd_ui_dioxus::logs::LINE_HEIGHT).ceil() as usize;
    let rendered = rendered_lines(&html);
    assert!(rendered > 0);
    assert!(
        rendered <= visible + 2 * OVERSCAN_LINES,
        "{rendered} lines rendered"
    );
    // Following: the window ends on the last line.
    assert!(html.contains("payment 9996 failed"));
    assert!(html.contains("/api/v1/orders/10000 "));
    assert!(!html.contains("/api/v1/orders/1 "));
    assert!(!html.contains("class=\"newlines\""));
}

#[test]
fn the_ring_drops_show_how_many_lines_went() {
    let fixture = detail_fixture(pod_detail());
    let target = kd_ui_dioxus::logs::target(&detail_pod(), DETAIL_APP_CONTAINER, true);
    fixture
        .data
        .logs
        .write()
        .apply_lines(1, &target, log_lines(10_050), 3);
    let html = render(fixture, detail_ui(detail_pod(), DetailTab::Logs));
    assert!(html.contains(">53 lignes plus anciennes retirées (tampon plein)<"));
}

#[test]
fn search_highlights_matches_and_counts_them() {
    let html = logs_page(LogState::Streaming, log_lines(100), |ui| {
        let logs = &mut ui.detail.as_mut().unwrap().logs;
        logs.search.draft = "ERROR".into();
        logs.search.current = 1;
        logs.scrolled_up_at = Some(100);
        logs.scroll_top = 0.0;
    });
    // 14 lines of 100 are errors (every 7th): "2 / 14", the count in its title.
    assert!(html.contains("title=\"14 résultats\""));
    assert!(html.contains(">2 / 14<"));
    assert!(html.contains("<mark>ERROR</mark>"));
    // The current match (line 14) is marked.
    let current = html.find("class=\"ll err hit\"").expect("current match");
    assert!(html[current..current + 600].contains("payment 14 failed"));
    assert_eq!(count(&html, " hit\""), 1, "one current match");

    let html = logs_page(LogState::Streaming, log_lines(10), |ui| {
        ui.detail.as_mut().unwrap().logs.search.draft = "panic".into();
    });
    assert!(html.contains("Aucun résultat pour"));
    assert!(html.contains("panic"));
    assert!(html.contains("class=\"lcount none\""));
    assert!(html.contains(">0 / 0<"));

    // The level filter combines with the search: among the error lines only.
    let html = logs_page(LogState::Streaming, log_lines(100), |ui| {
        let logs = &mut ui.detail.as_mut().unwrap().logs;
        logs.search.draft = "payment 7".into();
        logs.level = kd_ui_dioxus::logs::LevelFilter::Error;
    });
    // "payment 7" and "payment 70..77": 7 and 70 and 77 are errors (multiples of 7).
    assert!(html.contains(">1 / 3<"), "matches among the error lines");
    assert!(
        !html.contains("class=\"ll inf"),
        "the info lines are hidden"
    );
}

#[test]
fn scrolling_up_shows_the_resume_pill_with_the_new_lines() {
    let html = logs_page(LogState::Streaming, log_lines(500), |ui| {
        let logs = &mut ui.detail.as_mut().unwrap().logs;
        logs.scrolled_up_at = Some(488);
        logs.scroll_top = kd_ui_dioxus::logs::LINE_HEIGHT * 100.0;
    });
    assert!(html.contains("class=\"newlines\""));
    assert!(html.contains(">12 nouvelles lignes · reprendre<"));
    assert!(html.contains("class=\"kbd\">End</span>"));
    // The window is where the user scrolled, not at the end.
    assert!(html.contains("/api/v1/orders/101 "));
    assert!(!html.contains("/api/v1/orders/500 "));
}

#[test]
fn the_pill_counts_only_the_lines_the_level_filter_shows() {
    let line = |seq: u64, text: &str| LogLine {
        seq,
        at: None,
        text: text.to_string(),
        truncated: false,
        pod: None,
    };
    let mut lines: Vec<LogLine> = (1..=8).map(|seq| line(seq, "ERROR boom")).collect();
    lines.extend((9..=20).map(|seq| line(seq, "INFO ok")));
    let scrolled = |level| {
        move |ui: &mut UiState| {
            let logs = &mut ui.detail.as_mut().unwrap().logs;
            logs.level = level;
            logs.scrolled_up_at = Some(8);
        }
    };
    use kd_ui_dioxus::logs::LevelFilter;
    // Every line: the twelve info lines that came in are promised.
    let html = logs_page(
        LogState::Streaming,
        lines.clone(),
        scrolled(LevelFilter::All),
    );
    assert!(html.contains(">12 nouvelles lignes · reprendre<"));
    // Errors only: none of them is shown, so none is promised; the pill only resumes.
    let html = logs_page(LogState::Streaming, lines, scrolled(LevelFilter::Error));
    assert_eq!(rendered_lines(&html), 8);
    assert!(!html.contains("nouvelles lignes"));
    assert!(html.contains("class=\"newlines\""));
    assert!(html.contains("<span>Reprendre</span>"));
}

#[test]
fn log_text_is_drawn_as_text_nodes() {
    let lines = vec![LogLine {
        seq: 1,
        at: None,
        text: "<img src=x onerror=alert(1)> & <b>bold</b>".into(),
        truncated: true,
        pod: None,
    }];
    let html = logs_page(LogState::Streaming, lines, |_| {});
    assert!(html.contains(&esc("<img src=x onerror=alert(1)> & <b>bold</b>")));
    assert!(!html.contains("<img"));
    assert!(!html.contains("<b>bold"));
    assert!(html.contains(">ligne tronquée<"));
    for file in [
        include_str!("../../src/ui/detail.rs"),
        include_str!("../../src/ui/logs_tab.rs"),
    ] {
        assert!(!file.contains(concat!("dangerous_", "inner_html")));
    }
}

#[test]
fn no_catalog_key_leaks_into_the_detail() {
    let mut pages = vec![
        render(
            detail_fixture(pod_detail()),
            detail_ui(detail_pod(), DetailTab::Overview),
        ),
        render(
            detail_fixture(pod_detail()),
            detail_ui(detail_pod(), DetailTab::Events),
        ),
        logs_page(LogState::Streaming, log_lines(30), |ui| {
            let logs = &mut ui.detail.as_mut().unwrap().logs;
            logs.search.draft = "error".into();
            logs.scrolled_up_at = Some(1);
        }),
    ];
    let external_secret = external_secret_detail();
    let key = external_secret.key.clone();
    pages.push(render(
        detail_fixture(external_secret),
        detail_ui(key, DetailTab::Overview),
    ));
    for html in pages {
        for prefix in [
            "detail.",
            "logs.",
            "yaml.",
            "hint.",
            "container.",
            "condition.",
            "event_type.",
        ] {
            assert!(
                !html.contains(&format!(">{prefix}")) && !html.contains(&format!("\"{prefix}")),
                "a raw {prefix}* key is shown"
            );
        }
    }
}

#[test]
fn the_why_tab_of_an_application_and_a_certificate_draws_the_shared_why() {
    // A degraded Application: its "Why?" from its detail (no relations), the red dot of
    // the tab (its chain has a cause), "Where it comes from" under the chain.
    let key = fixture::argo_app("payments-api");
    let detail = fixture::resource_detail(key.clone(), fixture::argo_degraded_fields(), None);
    let html = render(
        detail_fixture(detail),
        detail_ui(key.clone(), DetailTab::Why),
    );
    assert!(html.contains("class=\"chain inline\""));
    assert!(html.contains("class=\"why-title\""));
    assert!(html.contains(">Pourquoi<i class=\"wdot\""));
    assert!(html.contains(">D&#39;où elle vient<"));
    assert!(html.contains("class=\"node reveal crit cause\""));
    assert!(!html.contains("Aucune relation connue"));
    // Synced and healthy: one quiet line, no dot.
    let detail = fixture::resource_detail(key.clone(), fixture::argo_healthy_fields(), None);
    let html = render(detail_fixture(detail), detail_ui(key, DetailTab::Why));
    assert!(html.contains("class=\"why-quiet\""));
    assert!(!html.contains("class=\"wdot\""));
    assert!(!html.contains("class=\"trace"));
    // A Certificate whose Challenge fails.
    let key = fixture::certificate("shop-tls");
    let detail = fixture::resource_detail(
        key.clone(),
        fixture::certificate_failing_fields(),
        Some(fixture::failing_issuance(fixture::NOW)),
    );
    let html = render(detail_fixture(detail), detail_ui(key, DetailTab::Why));
    assert!(html.contains(">Pourquoi<i class=\"wdot\""));
    assert!(html.contains(">Le défi ACME de <"));
    assert!(html.contains("class=\"tag root\">Cause racine<"));
}

/// The Why tab shows only while the object fails, and only on a Pod, an ExternalSecret,
/// an Application or a Certificate: a CrashLoop Pod has it with its red dot; the same
/// Pod running has none; a Deployment never has one (its owners and children are in
/// "Liés", how each is related in the tooltip of its kind); a healthy Application has
/// none, a degraded one has it with its dot.
#[test]
fn the_why_tab_shows_only_while_the_object_fails() {
    use kd_api::detail::{DetailStatus, DetailSummary};
    use kd_api::resources::{RelatedObject, RelationKind, ResourceId};
    use kd_api::rows::{ReadyCount, Severity};
    use kd_api::{Kind, ObjectKey};

    // The CrashLoop Pod: Why, with its dot.
    let html = render(
        detail_fixture(pod_detail()),
        detail_ui(detail_pod(), DetailTab::Overview),
    );
    assert!(html.contains(">Pourquoi<i class=\"wdot\""));

    // The same Pod running and ready: no Why tab, whatever the reducer noted.
    let mut running = pod_detail();
    running.header.status = DetailStatus::Pod {
        status: "Running".to_string(),
        severity: Severity::Healthy,
        ready: ReadyCount { ready: 2, total: 2 },
        restarts: 0,
    };
    let mut ui = detail_ui(detail_pod(), DetailTab::Overview);
    ui.detail.as_mut().expect("the detail").failing = false;
    let html = render(detail_fixture(running), ui);
    assert!(html.contains(">Vue d&#39;ensemble<"));
    assert!(!html.contains(">Pourquoi"), "a running Pod has no Why tab");

    // Between two crashes its Status says "Running": it fails until the last one is old.
    let after = |crash_loop_until: i64| {
        let mut started = pod_detail();
        started.header.status = DetailStatus::Pod {
            status: "Running".to_string(),
            severity: Severity::Warning,
            ready: ReadyCount { ready: 1, total: 2 },
            restarts: 4,
        };
        if let DetailSummary::Pod(pod) = &mut started.summary {
            pod.crash_loop_until = Some(crash_loop_until);
        }
        let ui = detail_ui(detail_pod(), DetailTab::Overview);
        render(detail_fixture(started), ui)
    };
    let html = after(fixture::NOW + 60_000);
    assert!(html.contains(">Pourquoi<i class=\"wdot\""));
    assert!(
        html.contains(">Running · 4 redémarrages<"),
        "as the cluster says"
    );
    assert!(!after(fixture::NOW - 1).contains(">Pourquoi"));

    // A Deployment, failing or not: no Why tab; its ReplicaSet is in "Liés".
    let key = ObjectKey::namespaced(
        Kind::Resource(ResourceId::of("apps", "deployments")),
        "checkout",
        "checkout-api",
    );
    let mut detail = fixture::resource_detail(key.clone(), Vec::new(), None);
    if let DetailSummary::Resource(summary) = &mut detail.summary {
        summary.severity = Severity::Failing;
        summary.relations = vec![RelatedObject {
            relation: RelationKind::Child,
            label: None,
            kind_name: "ReplicaSet".to_string(),
            namespace: Some("checkout".to_string()),
            name: "checkout-api-7d9f8".to_string(),
            key: None,
        }];
    }
    let html = render(detail_fixture(detail), detail_ui(key, DetailTab::Overview));
    assert!(!html.contains(">Pourquoi"), "a Deployment has no Why tab");
    assert!(html.contains(">Liés<"));
    assert!(html.contains("title=\"ReplicaSet · Enfant\""));
    assert!(html.contains(">ReplicaSet</span>"));
    assert!(html.contains(">checkout-api-7d9f8<"));

    // An Application: no Why tab while it is synced and healthy, Why with its dot once
    // it is degraded.
    let key = fixture::argo_app("payments-api");
    let healthy = fixture::resource_detail(key.clone(), fixture::argo_healthy_fields(), None);
    let mut ui = detail_ui(key.clone(), DetailTab::Overview);
    ui.detail.as_mut().expect("the detail").failing = false;
    let html = render(detail_fixture(healthy), ui);
    assert!(
        !html.contains(">Pourquoi"),
        "a healthy Application has no Why tab"
    );
    let degraded = fixture::resource_detail(key.clone(), fixture::argo_degraded_fields(), None);
    let html = render(
        detail_fixture(degraded),
        detail_ui(key, DetailTab::Overview),
    );
    assert!(html.contains(">Pourquoi<i class=\"wdot\""));
}

/// The `<button …>` tag that holds `label`.
fn button_with<'a>(html: &'a str, label: &str) -> &'a str {
    let at = html.find(label).unwrap_or_else(|| panic!("{label}"));
    let start = html[..at].rfind("<button").expect("its button");
    &html[start..at]
}

/// The action bar of a Service detail: "Redirection de port… ⇧F", then "Supprimer… ⌘⌫"
/// in the danger style of the bar, then "⋯" (no Logs, no Shell); a click on each only
/// asks the host (the request of `⇧F`, of ⌘⌫). A ConfigMap has Delete only. Without a
/// confirmed identity both are disabled, their reason in their tooltip and their
/// accessible description.
#[test]
fn a_service_detail_shows_port_forward_and_delete_on_its_bar() {
    use kd_api::protected::ProtectedAction;
    use kd_api::resources::ResourceId;
    use kd_api::{Command, Kind, ObjectKey};
    use kd_ui_dioxus::actions::{ObjectAction, Surface, click};
    use kd_ui_dioxus::keys::Effect;

    let service = ObjectKey::namespaced(
        Kind::Resource(ResourceId::of("", "services")),
        "payments",
        "api",
    );
    let page = |fixture: Fixture, key: &ObjectKey| {
        let html = render(fixture, detail_ui(key.clone(), DetailTab::Overview));
        let at = html
            .find("class=\"mb-right\"")
            .expect("the right of the bar");
        html[at..].to_string()
    };
    let detail = || fixture::resource_detail(service.clone(), Vec::new(), None);
    let bar = page(detail_fixture(detail()), &service);
    let forward = bar
        .find(">Redirection de port…<span class=\"kbd\">⇧F</span>")
        .expect("Port-forward");
    let delete = bar
        .find(">Supprimer…<span class=\"kbd\">⌘⌫</span>")
        .expect("Delete");
    let more = bar.find("aria-label=\"Plus d&#39;actions\"").expect("⋯");
    assert!(forward < delete && delete < more);
    assert!(button_with(&bar, ">Supprimer…").contains("class=\"btn delete\""));
    assert!(!button_with(&bar, ">Supprimer…").contains("disabled"));
    assert!(!bar[..more].contains(">Shell<") && !bar[..more].contains(">Logs<"));

    // The clicks only ask the host.
    let sent = |effects: Vec<Effect>| -> Vec<Command> {
        effects
            .into_iter()
            .filter_map(|effect| match effect {
                Effect::Send { command, .. } => Some(command),
                _ => None,
            })
            .collect()
    };
    let mut ui = detail_ui(service.clone(), DetailTab::Overview);
    assert_eq!(
        sent(click(
            &mut ui,
            Surface::Detail,
            &service,
            ObjectAction::PortForward
        )),
        vec![Command::RequestPortForward {
            object: service.clone(),
            remote_port: None,
            local_port: None,
        }]
    );
    assert_eq!(
        sent(click(
            &mut ui,
            Surface::Detail,
            &service,
            ObjectAction::Delete
        )),
        vec![Command::RequestProtectedAction {
            action: ProtectedAction::Delete {
                object: service.clone(),
            },
        }]
    );

    // A ConfigMap: Delete only.
    let config_map = ObjectKey::namespaced(
        Kind::Resource(ResourceId::of("", "configmaps")),
        "payments",
        "settings",
    );
    let bar = page(
        detail_fixture(fixture::resource_detail(
            config_map.clone(),
            Vec::new(),
            None,
        )),
        &config_map,
    );
    assert!(bar.contains(">Supprimer…<"));
    assert!(!bar.contains(">Redirection de port…<"));

    // An identity not confirmed: both disabled with the reason.
    let mut fixture = detail_fixture(detail());
    fixture.status.connection.identity = kd_api::connection::IdentityStatus::Unconfirmed;
    let bar = page(fixture, &service);
    for (label, id) in [
        (">Redirection de port…", "detail-forward-reason"),
        (">Supprimer…", "detail-delete-reason"),
    ] {
        let tag = button_with(&bar, label);
        assert!(tag.contains("aria-disabled=\"true\""), "{tag}");
        assert!(tag.contains(&format!("aria-describedby=\"{id}\"")), "{tag}");
        assert!(bar.contains(&format!("<span id=\"{id}\" class=\"protected-reason vh\">")));
    }
}

/// The "⋯" of the drawer of a Pod has "Copier le nom" and "Copier la chaîne". Without a
/// confirmed identity, its protected buttons are disabled, the reason in their tooltip
/// and their accessible description.
#[test]
fn the_drawer_of_a_pod_has_its_copies_and_its_disabled_reasons() {
    let mut ui = detail_ui(detail_pod(), DetailTab::Overview);
    ui.screen = kd_ui_dioxus::state::Screen::Pods;
    if let Some(detail) = ui.detail.as_mut() {
        detail.menu = true;
    }
    let html = render(detail_fixture(pod_detail()), ui.clone());
    let at = html.find("class=\"dactions\"").expect("the action row");
    let row = &html[at..];
    let copy_name = row.find(">Copier le nom<").expect("Copier le nom");
    let copy_chain = row.find(">Copier la chaîne<").expect("Copier la chaîne");
    assert!(copy_name < copy_chain);
    let mut fixture = detail_fixture(pod_detail());
    fixture.status.connection.identity = kd_api::connection::IdentityStatus::Unconfirmed;
    let html = render(fixture, ui);
    let reason = Catalog::french_utc().message(
        Code::ProtectedIdentityUnconfirmed,
        &Params::new(),
        fixture::NOW,
    );
    assert!(
        html.contains(&format!("title=\"{}\"", esc(&reason))),
        "{html}"
    );
    for label in [">Redirection de port…<", ">Supprimer…<"] {
        assert!(
            button_with(&html, label).contains("aria-disabled=\"true\""),
            "{label}"
        );
    }
}

/// The "Ports" section of a Service: one row per port as kubectl writes it, with its
/// nodePort; one "Rediriger…" per TCP port and none on a UDP port; the text lines of
/// the ports are not drawn twice. The click asks for the dialog with that remote port. A
/// running forward of a port shows its address and "Arrêter" instead; without a
/// confirmed identity the buttons are disabled with the reason of the bar's
/// "Redirection de port…".
#[test]
fn a_service_detail_has_one_forward_per_tcp_port() {
    use kd_api::detail::{DetailSummary, PortView};
    use kd_api::port_forward::{ForwardKind, ForwardState, PortForward};
    use kd_api::resources::{ResourceId, SummaryField};
    use kd_api::{Command, Kind, ObjectKey};
    use kd_ui_dioxus::actions::forward_port;
    use kd_ui_dioxus::keys::Effect;

    let service = ObjectKey::namespaced(
        Kind::Resource(ResourceId::of("", "services")),
        "payments",
        "api",
    );
    let port = |name: &str, number: u16, target: Option<&str>, protocol: &str| PortView {
        name: Some(name.to_string()),
        port: number,
        target_port: target.map(str::to_string),
        protocol: protocol.to_string(),
        node_port: None,
        container: None,
    };
    let detail = || {
        let line = |value: &str| SummaryField {
            label: "kinds.field.service_port".to_string(),
            value: value.to_string(),
        };
        let mut detail = fixture::resource_detail(
            service.clone(),
            vec![line("http 80→8080/TCP nodePort 30080"), line("dns 53/UDP")],
            None,
        );
        if let DetailSummary::Resource(summary) = &mut detail.summary {
            summary.ports = vec![
                PortView {
                    node_port: Some(30080),
                    ..port("http", 80, Some("8080"), "TCP")
                },
                port("dns", 53, Some("53"), "UDP"),
                port("grpc", 9000, Some("grpc"), "TCP"),
            ];
        }
        detail
    };
    let section = |html: &str| {
        let at = html
            .find("class=\"dsec ports-part\"")
            .expect("the Ports section");
        let end = html[at..].find("</section>").expect("its end");
        html[at..at + end].to_string()
    };
    let html = render(
        detail_fixture(detail()),
        detail_ui(service.clone(), DetailTab::Overview),
    );
    let ports = section(&html);
    assert!(ports.contains("<h3>Ports</h3>"));
    let rows: Vec<&str> = ports.split("<li ").skip(1).collect();
    assert_eq!(rows.len(), 3, "{ports}");
    assert!(rows[0].contains(">http 80→8080/TCP<") && rows[0].contains(">nodePort 30080<"));
    assert!(rows[1].contains(">dns 53/UDP<") && !rows[1].contains("<button"));
    assert!(rows[2].contains(">grpc 9000→grpc/TCP<"));
    assert_eq!(count(&ports, ">Rediriger…<"), 2);
    assert!(button_with(rows[0], ">Rediriger…<").contains("aria-label=\"Rediriger le port 80…\""));
    assert!(!button_with(rows[0], ">Rediriger…<").contains("disabled"));
    // The text lines of the ports are not drawn as fields too.
    assert!(!html.contains("http 80→8080/TCP nodePort 30080"));

    // The click asks the host for the dialog with that remote port, nothing else.
    let mut ui = detail_ui(service.clone(), DetailTab::Overview);
    let sent: Vec<Command> = forward_port(&mut ui, &service, 80)
        .into_iter()
        .filter_map(|effect| match effect {
            Effect::Send { command, .. } => Some(command),
            _ => None,
        })
        .collect();
    assert_eq!(
        sent,
        vec![Command::RequestPortForward {
            object: service.clone(),
            remote_port: Some(80),
            local_port: None,
        }]
    );

    // A running forward of port 80: its address (a link once Active) and "Arrêter"; an
    // ended forward of port 9000 changes nothing.
    let mut running = detail_fixture(detail());
    let forward = |id: u64, remote: u16, local: u16, state: ForwardState| PortForward {
        id,
        object: service.clone(),
        kind: ForwardKind::Service,
        local_port: local,
        remote_port: remote,
        state,
    };
    running.status.forwards = vec![
        forward(2, 80, 8080, ForwardState::Active),
        forward(1, 9000, 9000, ForwardState::Stopped),
    ];
    let html = render(running, detail_ui(service.clone(), DetailTab::Overview));
    let ports = section(&html);
    let rows: Vec<&str> = ports.split("<li ").skip(1).collect();
    assert!(
        rows[0].contains("href=\"http://127.0.0.1:8080\""),
        "{}",
        rows[0]
    );
    assert!(rows[0].contains(">127.0.0.1:8080<"));
    assert!(rows[0].contains("class=\"dot active\""));
    assert!(
        button_with(rows[0], ">Arrêter<")
            .contains("aria-label=\"Arrêter la redirection du port 80\"")
    );
    assert!(!rows[0].contains(">Rediriger…<"));
    assert!(rows[2].contains(">Rediriger…<"));

    // Without a confirmed identity: disabled, described by the reason of the bar.
    let mut unconfirmed = detail_fixture(detail());
    unconfirmed.status.connection.identity = kd_api::connection::IdentityStatus::Unconfirmed;
    let html = render(unconfirmed, detail_ui(service.clone(), DetailTab::Overview));
    let ports = section(&html);
    let tag = button_with(&ports, ">Rediriger…<");
    assert!(tag.contains("aria-disabled=\"true\""), "{tag}");
    assert!(
        tag.contains("aria-describedby=\"detail-forward-reason\""),
        "{tag}"
    );
    assert!(html.contains("<span id=\"detail-forward-reason\" class=\"protected-reason vh\">"));
}

/// The ports of a container of a Pod, and of the template of a Deployment (each with
/// its container), have the same "Rediriger…".
#[test]
fn pod_containers_and_deployment_templates_forward_their_ports() {
    use kd_api::detail::{DetailSummary, PortView};
    use kd_api::resources::ResourceId;
    use kd_api::{Kind, ObjectKey};

    let html = render(
        detail_fixture(pod_detail()),
        detail_ui(detail_pod(), DetailTab::Overview),
    );
    let at = html
        .find("class=\"ports\"")
        .expect("the ports of the app container");
    let end = html[at..].find("</ul>").expect("their end");
    let ports = &html[at..at + end];
    assert!(ports.contains(">http 8080/TCP<"), "{ports}");
    assert!(button_with(ports, ">Rediriger…<").contains("aria-label=\"Rediriger le port 8080…\""));
    // Only the app container declares a port.
    assert_eq!(count(&html, "class=\"ports\""), 1);

    let deployment = ObjectKey::namespaced(
        Kind::Resource(ResourceId::of("apps", "deployments")),
        "payments",
        "api",
    );
    let mut detail = fixture::resource_detail(deployment.clone(), Vec::new(), None);
    if let DetailSummary::Resource(summary) = &mut detail.summary {
        summary.ports = vec![PortView {
            name: Some("http".to_string()),
            port: 8080,
            target_port: None,
            protocol: "TCP".to_string(),
            node_port: None,
            container: Some("web".to_string()),
        }];
    }
    let html = render(
        detail_fixture(detail),
        detail_ui(deployment, DetailTab::Overview),
    );
    let at = html
        .find("class=\"dsec ports-part\"")
        .expect("the Ports section");
    let ports = &html[at..];
    assert!(ports.contains(">web<") && ports.contains(">http 8080/TCP<"));
    assert!(ports.contains(">Rediriger…<"));
}

// ------------------------------------------------------------- the logs of a workload

/// The Pods of the Deployment of [`workload_page`], and one that just went away.
const PODS: [&str; 4] = [
    "payments-api-7d9f8b6c5-k2x9p",
    "payments-api-7d9f8b6c5-r8mzt",
    "payments-api-7d9f8b6c5-w4hqs",
    "payments-api-5c8d7f9b4-tj6vn",
];

fn deployment() -> ObjectKey {
    let kind = Kind::Resource(ResourceId::of("apps", "deployments"));
    ObjectKey::namespaced(kind, "payments", "payments-api")
}

/// The detail of [`deployment`] with `count` Pods: the first three of [`PODS`], then
/// others; `app` restarted in the first one.
fn workload_detail(count: u32) -> DetailView {
    let mut detail = fixture::resource_detail(deployment(), Vec::new(), None);
    if let DetailSummary::Resource(summary) = &mut detail.summary {
        summary.kind_name = "Deployment".to_string();
        summary.pods = Some(Box::new(WorkloadPods {
            pods: (0..count)
                .map(|index| WorkloadPod {
                    name: match index {
                        0..3 => PODS[index as usize].to_string(),
                        _ => format!("payments-api-7d9f8b6c5-pod{index:02}"),
                    },
                    restarted: (index == 0)
                        .then(|| "app".to_string())
                        .into_iter()
                        .collect(),
                })
                .collect(),
            containers: vec![
                WorkloadContainer {
                    name: "migrate".to_string(),
                    role: ContainerRole::Init,
                },
                WorkloadContainer {
                    name: "app".to_string(),
                    role: ContainerRole::Regular,
                },
            ],
            default_container: Some("app".to_string()),
        }));
    }
    detail
}

/// Lines of the Pods of [`PODS`], half a second apart, as the host gives them: Pod by
/// Pod.
fn workload_lines() -> Vec<LogLine> {
    let texts = [
        (0, "INFO  POST /api/v1/checkout 201 41ms"),
        (0, "INFO  POST /api/v1/checkout 201 38ms"),
        (3, "INFO  shutting down: SIGTERM received"),
        (1, "WARN  payment provider slow: 1840ms (attempt 1/3)"),
        (1, "ERROR payment provider timeout after 3000ms"),
        (1, "    at PaymentClient.charge (/srv/app/payment.js:88:13)"),
        (3, "INFO  drained 12 connections, bye"),
        (2, "INFO  listening on :8080"),
        (0, "INFO  GET /healthz 200 1ms"),
        (2, "INFO  GET /healthz 200 1ms"),
        (1, "INFO  payment provider back: 212ms"),
        (0, "INFO  POST /api/v1/checkout 201 44ms"),
    ];
    let total = i64::try_from(texts.len()).expect("a few lines");
    let mut lines: Vec<(usize, i64, &str)> = texts
        .iter()
        .zip(0..)
        .map(|((pod, text), place)| (*pod, fixture::NOW - (total - place) * 500, *text))
        .collect();
    lines.sort_by_key(|(pod, at, _)| (*pod, *at));
    lines
        .into_iter()
        .zip(1..)
        .map(|((pod, at, text), seq)| LogLine {
            seq,
            at: Some(at),
            text: text.to_string(),
            truncated: false,
            pod: Some(PODS[pod].to_string()),
        })
        .collect()
}

/// The drawer of [`deployment`] on its Logs tab, beside the list of the Deployments.
fn workload_drawer(pods: u32) -> (Fixture, UiState) {
    let (mut fixture, mut ui) = fixture::group::deployments();
    let mut list = (*fixture.kind_view).clone();
    list.table.checks = Default::default();
    fixture.kind_view = std::sync::Arc::new(list);
    fixture.data.detail = Some(Box::new(workload_detail(pods)));
    ui.detail = detail_ui(deployment(), DetailTab::Logs).detail;
    ui.focus = Region::Detail;
    if let Some(detail) = ui.detail.as_mut() {
        detail.failing = false;
        detail.logs.container = Some("app".to_string());
        detail.logs.previous = false;
    }
    (fixture, ui)
}

/// The Logs tab of [`deployment`] in `state`, its Pods read as `pods` says.
fn workload_page(
    name: &str,
    state: LogState,
    lines: Vec<LogLine>,
    pods: LogPods,
    change: impl FnOnce(&mut UiState),
) -> String {
    let (fixture, mut ui) = workload_drawer(pods.total);
    let target = kd_ui_dioxus::logs::target(&deployment(), "app", false);
    {
        let mut buffer = fixture.data.logs.write();
        buffer.apply_lines(1, &target, lines, 0);
        buffer.apply_pods(1, &target, pods);
        buffer.apply_state(1, &target, state);
    }
    change(&mut ui);
    let html = render(fixture, ui);
    dump_page(name, &html, &Catalog::french_utc());
    html
}

fn three_pods() -> LogPods {
    LogPods {
        total: 3,
        read: 3,
        ..LogPods::default()
    }
}

#[test]
fn the_logs_of_a_workload_name_the_pod_of_each_line_in_time_order() {
    let html = workload_page(
        "workload-logs",
        LogState::Streaming,
        workload_lines(),
        three_pods(),
        |_| {},
    );
    assert_eq!(rendered_lines(&html), 12);
    // In time order across the Pods, which came one after the other.
    let places: Vec<usize> = [
        "201 41ms",
        "SIGTERM",
        "slow: 1840ms",
        "drained 12",
        "201 44ms",
    ]
    .iter()
    .map(|text| html.find(text).expect("the line is drawn"))
    .collect();
    assert!(places.is_sorted(), "{places:?}");
    // The end of the name of the Pod on each line, its full name in the tooltip; the
    // first line of a run of one Pod is brighter.
    assert_eq!(count(&html, ">r8mzt</span>"), 4);
    assert!(html.contains("title=\"payments-api-7d9f8b6c5-r8mzt\""));
    assert!(html.contains("class=\"pd first\""));
    assert!(html.contains("class=\"pd\""));
    // The Pod selector (every Pod), beside the container one.
    assert!(html.contains("Tous les Pods (3)"));
    assert!(html.contains(">payments-api-7d9f8b6c5-w4hqs</option>"));
    assert!(html.contains("migrate · init"));
    // Every Pod is read: nothing to say.
    assert!(!html.contains("class=\"log-state"), "no state line");
}

/// Whether each text of the state line of the logs has the dot that leads to the next one.
fn dots(html: &str) -> Vec<bool> {
    let line = &html[html.find("class=\"log-state").expect("the state line")..];
    let line = &line[..line.find("</div>").expect("its end")];
    line.split("<span class=\"")
        .skip(1)
        .map(|span| span.split('"').next().unwrap_or(span).contains("log-dot"))
        .collect()
}

#[test]
fn the_logs_of_a_workload_say_what_is_not_read_and_what_changed() {
    let page = |name: &str, pods: LogPods, change: fn(&mut UiState)| {
        workload_page(name, LogState::Streaming, workload_lines(), pods, change)
    };
    let rollout = LogPods {
        waiting: 1,
        read: 2,
        change: Some(LogPodsChange {
            at: fixture::NOW - 20_000,
            joined: vec![PODS[1].to_string(), PODS[2].to_string()],
            left: vec![PODS[3].to_string()],
        }),
        ..three_pods()
    };
    let html = page("workload-logs-rollout", rollout.clone(), |ui| {
        ui.detail.as_mut().expect("a detail").logs.timestamps = true;
    });
    assert!(html.contains(&esc("1 Pod n'a pas encore démarré")));
    assert!(html.contains("2 nouveaux Pods"));
    assert!(html.contains("1 Pod parti\u{a0}: tj6vn, ses lignes restent"));
    // A dot after each of them but the last one.
    assert_eq!(dots(&html), [true, true, true, false]);
    // Two minutes later the rollout is old news; the Pod that waits is not.
    let mut old = rollout;
    if let Some(change) = old.change.as_mut() {
        change.at = fixture::NOW - 180_000;
    }
    let html = page("workload-logs-old", old, |_| {});
    assert!(html.contains(&esc("1 Pod n'a pas encore démarré")));
    assert_eq!(dots(&html), [true, false]);
    assert!(!html.contains("nouveaux Pods"));
    // The limit, in words, and what to do about it.
    let limit = LogPods {
        total: 34,
        read: 20,
        over_limit: 14,
        ..LogPods::default()
    };
    let html = page("workload-logs-limit", limit, |_| {});
    assert!(html.contains("20 Pods lus sur 34, 20 flux au plus."));
    assert!(html.contains("Choisissez un Pod"));
    // A stream cut while the others go on: "Reprendre" opens it again.
    let cut = LogPods {
        read: 2,
        cut: 1,
        ..three_pods()
    };
    let html = page("workload-logs-cut", cut, |_| {});
    assert!(html.contains("1 Pod coupé"));
    assert!(html.contains("class=\"btn small resume\""));
}

#[test]
fn a_workload_without_pod_or_without_the_right_says_so() {
    let none = workload_page(
        "workload-logs-none",
        LogState::NoPod,
        Vec::new(),
        LogPods::default(),
        |_| {},
    );
    assert!(none.contains(&esc("Aucun Pod pour l'instant.")));
    assert!(
        !none.contains(&esc("Aucune ligne pour l'instant")),
        "said once"
    );
    let refused = LogState::Failed {
        code: Code::RbacForbidden,
        params: params(&[
            (param::VERB, "get"),
            (param::RESOURCE, "pods/log"),
            (param::NAMESPACE, "payments"),
        ]),
    };
    let html = workload_page(
        "workload-logs-refused",
        refused,
        Vec::new(),
        three_pods(),
        |_| {},
    );
    assert!(html.contains("get pods/log dans payments"));
}

#[test]
fn one_pod_of_a_workload_keeps_the_selector_and_drops_the_column() {
    let (fixture, mut ui) = workload_drawer(3);
    let pod = ObjectKey::namespaced(Kind::Pod, "payments", PODS[0]);
    let target = kd_ui_dioxus::logs::target(&pod, "app", false);
    {
        let mut buffer = fixture.data.logs.write();
        buffer.apply_lines(1, &target, log_lines(40), 0);
        buffer.apply_state(1, &target, LogState::Streaming);
    }
    if let Some(detail) = ui.detail.as_mut() {
        detail.logs.pod = Some(PODS[0].to_string());
    }
    let html = render(fixture, ui);
    dump_page("workload-logs-one", &html, &Catalog::french_utc());
    assert!(html.contains(">payments-api-7d9f8b6c5-k2x9p</span>"));
    assert!(!html.contains("class=\"pd"), "one Pod: no column");
}

/// The same page by night, in the smallest window and wrapped, for a look.
#[test]
fn the_logs_of_a_workload_draw_in_every_light_and_layout() {
    for (name, change) in [
        (
            "night",
            (|ui| ui.light.system = Light::Night) as fn(&mut UiState),
        ),
        ("small", |ui| {
            ui.window.width = 1100.0;
            ui.window.height = 700.0;
        }),
        ("wrap", |ui| {
            let logs = &mut ui.detail.as_mut().expect("a detail").logs;
            logs.wrap = true;
            logs.timestamps = true;
        }),
    ] {
        let html = workload_page(
            &format!("workload-logs-{name}"),
            LogState::Streaming,
            workload_lines(),
            three_pods(),
            change,
        );
        // Wrap measures its columns on a hidden row.
        let probe = count(&html, "class=\"ll probe\"");
        assert_eq!(rendered_lines(&html) - probe, 12, "{name}");
    }
}

/// What the app says of a Secret is one list of facts: its API version, then what its row of the
/// open table holds.
#[test]
fn the_facts_of_a_secret_are_one_list() {
    let key = ObjectKey::namespaced(Kind::Secret, "payments", "login");
    let mut detail = fixture::resource_detail(key.clone(), Vec::new(), None);
    if let DetailSummary::Resource(summary) = &mut detail.summary {
        summary.kind_name = "Secret".to_string();
        summary.api_version = "v1".to_string();
    }
    let mut fixture = detail_fixture(detail);
    let secrets = ResourceKind {
        kind: Kind::Secret,
        category: KindCategory::Config,
        ..generic_kind("", "secrets", "Secret")
    };
    let columns = ["Name", "Type", "Data"];
    fixture.kind_view = Arc::new(table_of(
        secrets.id,
        &columns,
        &key,
        &["login", "Opaque", "2"],
    ));
    fixture.kinds = Arc::new(KindList {
        kinds: vec![secrets],
        ..KindList::default()
    });
    let html = render(fixture, detail_ui(key, DetailTab::Overview));
    assert_eq!(count(&html, "<dl class=\"kv\">"), 1, "{html}");
    let list = html.split("<dl class=\"kv\">").nth(1).expect("the facts");
    let list = list.split("</dl>").next().expect("its end");
    let mut last = 0;
    for part in [
        ">Version d&#39;API</dt><dd class=\"mono\">v1<",
        ">Type de Secret</dt><dd class=\"mono\">Opaque<",
        ">Nombre de clés</dt><dd class=\"mono\">2<",
    ] {
        let at = list[last..]
            .find(part)
            .unwrap_or_else(|| panic!("{part} missing or out of order: {list}"));
        last += at;
    }
}

/// The button of a CustomResourceDefinition names the table as its entry of the sidebar does.
#[test]
fn the_table_of_a_definition_has_the_name_of_its_entry() {
    let group = "external-secrets.io";
    for (plural, name, label) in [
        ("secretstores", "SecretStore", "SecretStores"),
        ("externalsecrets", "ExternalSecret", "External Secrets"),
        // The catalog has no word for it: its Kubernetes kind.
        ("widgets", "Widget", "Widget"),
    ] {
        let fields = [
            ("kinds.field.crd_group", group),
            ("kinds.field.crd_kind", name),
            ("kinds.field.crd_plural", plural),
        ]
        .map(|(label, value)| SummaryField {
            label: label.to_string(),
            value: value.to_string(),
        });
        let definitions = ResourceKind {
            namespaced: false,
            category: KindCategory::Cluster,
            ..generic_kind(
                "apiextensions.k8s.io",
                "customresourcedefinitions",
                "CustomResourceDefinition",
            )
        };
        let key = ObjectKey::cluster(definitions.kind, &format!("{plural}.{group}"));
        let detail = fixture::resource_detail(key.clone(), fields.to_vec(), None);
        let mut served = ResourceKind {
            category: KindCategory::Custom,
            ..generic_kind(group, plural, name)
        };
        if name == "ExternalSecret" {
            served.kind = Kind::ExternalSecret;
        }
        let mut fixture = detail_fixture(detail);
        fixture.kinds = Arc::new(KindList {
            kinds: vec![definitions, served],
            ..KindList::default()
        });
        let html = render(fixture, detail_ui(key, DetailTab::Overview));
        let button = format!(">Ouvrir le tableau des {label}</button>");
        assert!(html.contains(&button), "{button}: {html}");
    }
}

/// The type of a condition may be cut: its tooltip has it whole, then the message.
#[test]
fn the_tooltip_of_a_condition_has_its_whole_type() {
    let long = "accesscontextmanager.cnrm.cloud.google.com/AccessLevelConditionsReconciled";
    let conditions = |message: Option<&str>| {
        vec![ConditionView {
            condition_type: long.to_string(),
            status: ConditionState::True,
            reason: None,
            message: message.map(str::to_string),
            last_transition_at: None,
        }]
    };
    let deployments = generic_kind("apps", "deployments", "Deployment");
    let key = ObjectKey::namespaced(deployments.kind, "payments", "api");
    for (message, title) in [
        (Some("Up to date"), format!("title=\"{long}\nUp to date\"")),
        (None, format!("title=\"{long}\"")),
    ] {
        let mut pod = pod_detail();
        let DetailSummary::Pod(summary) = &mut pod.summary else {
            panic!("the summary of a Pod");
        };
        summary.conditions = conditions(message);
        let html = render(
            detail_fixture(pod),
            detail_ui(detail_pod(), DetailTab::Overview),
        );
        assert!(html.contains(&format!("class=\"cond\" {title}")), "{html}");

        let mut detail = fixture::resource_detail(key.clone(), Vec::new(), None);
        let DetailSummary::Resource(summary) = &mut detail.summary else {
            panic!("the summary of a resource");
        };
        summary.kind_name = "Deployment".to_string();
        summary.conditions = conditions(message);
        let mut fixture = detail_fixture(detail);
        fixture.kinds = Arc::new(KindList {
            kinds: vec![deployments.clone()],
            ..KindList::default()
        });
        let html = render(fixture, detail_ui(key.clone(), DetailTab::Overview));
        assert!(html.contains(&format!("class=\"cond\" {title}")), "{html}");
    }
}
