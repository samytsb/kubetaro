//! A Rollout of Argo Rollouts and an ApplicationSet of Argo CD on screen, rendered headless
//! with dioxus-ssr: where a canary or a blue-green stands, its analyses, the popup of an
//! order; why an ApplicationSet creates nothing, and its Applications by step.

use std::sync::Arc;

use dioxus::prelude::*;
use kd_api::application_set::{ApplicationSetDepth, SetWhy};
use kd_api::argo_rollout::{RolloutDepth, Why};
use kd_api::argo_rollout::{RolloutFacts, RolloutOrder, RolloutRuns, RunsRefused, StepChange};
use kd_api::detail::DetailTab;
use kd_api::resources::{CellValue, ColumnDef, ColumnType, GenericRow, KindView};
use kd_api::rows::Severity;
use kd_api::{Code, Kind, ObjectKey};
use kd_catalog::{Catalog, Locale};
use kd_tokens::room::Light;
use kd_ui_dioxus::argo_tabs::{ArgoTabs, Scrolled};
use kd_ui_dioxus::fixture::application_set::{
    self as sets, application_set, by_steps, failing, made,
};
use kd_ui_dioxus::fixture::argo_rollout::{
    self as rollouts, aborted, aborted_runs, blue_green, blue_green_runs, canary, canary_runs,
    healthy, order_confirmation, promote_facts, rollout,
};
use kd_ui_dioxus::fixture::detail_ui;
use kd_ui_dioxus::fixture::fleet::dump_page_at;
use kd_ui_dioxus::protected::fixture::popup_open;
use kd_ui_dioxus::source::{Fixture, Source};
use kd_ui_dioxus::state::{Screen, UiState, WindowSize};
use kd_ui_dioxus::ui::{App, AppContext};

const WINDOW: WindowSize = WindowSize {
    width: 1440.0,
    height: 900.0,
};

const SMALL: WindowSize = WindowSize {
    width: 1100.0,
    height: 700.0,
};

/// Draws `ui` over `source` in `locale`, and dumps it when `KD_DIOXUS_DUMP_DIR` is set.
fn draw(name: &str, source: &Source, mut ui: UiState, locale: Locale, light: Light) -> String {
    let catalog = Catalog::french_utc().with_locale(locale);
    if ui.window == WindowSize::default() {
        ui.window = WINDOW;
    }
    let window = ui.window;
    ui.language = locale;
    ui.light.system = light;
    let mut dom = VirtualDom::new(App).with_root_context(AppContext {
        source: source.clone(),
        catalog: catalog.clone(),
        preferences: None,
        initial: ui,
        downloads: None,
    });
    dom.rebuild_in_place();
    let html = dioxus_ssr::render(&dom);
    for key in ["argo_rollout.", "application_set."] {
        assert!(!html.contains(key), "{name} shows the key of a text");
    }
    dump_page_at(name, &html, &catalog, window);
    html
}

/// The page `name` in both modes, in German and in a small window. The French one is returned,
/// with plain spaces and quotes.
fn page(name: &str, fixture: Fixture, ui: UiState) -> String {
    let source = Source::fixture(fixture);
    let small = UiState {
        window: SMALL,
        ..ui.clone()
    };
    let night = format!("{name}-night");
    draw(&night, &source, ui.clone(), Locale::Fr, Light::Night);
    let german = format!("{name}-de");
    draw(&german, &source, ui.clone(), Locale::De, Light::Day);
    draw(
        &format!("{name}-small"),
        &source,
        small,
        Locale::Fr,
        Light::Day,
    );
    draw(name, &source, ui, Locale::Fr, Light::Day)
        .replace(['\u{a0}', '\u{202f}'], " ")
        .replace("&#39;", "'")
        .replace("&#34;", "\"")
        .replace("&#62;", ">")
}

/// The detail of `object` on `tab`, its lists as tall as in the window.
fn on(object: ObjectKey, tab: DetailTab, change: impl FnOnce(&mut ArgoTabs)) -> UiState {
    let mut ui = detail_ui(object.clone(), tab);
    if let Kind::Resource(id) = object.kind {
        ui.screen = Screen::Kind(id);
    }
    let argo = &mut ui.detail.as_mut().expect("a detail").argo;
    argo.runs_at.height = 640.0;
    argo.made_at.height = 640.0;
    change(argo);
    ui
}

fn overview(name: &str, depth: RolloutDepth, runs: Option<RolloutRuns>) -> String {
    let ui = on(rollout(), DetailTab::Overview, |_| {});
    page(name, rollouts::fixture(depth, runs), ui)
}

fn analyses(
    name: &str,
    depth: RolloutDepth,
    runs: Option<RolloutRuns>,
    run: Option<&str>,
) -> String {
    let ui = on(rollout(), DetailTab::Analyses, |argo| {
        argo.run = run.map(str::to_string);
    });
    page(name, rollouts::fixture(depth, runs), ui)
}

fn set(name: &str, depth: ApplicationSetDepth, tab: DetailTab) -> String {
    page(
        name,
        sets::fixture(depth),
        on(application_set(), tab, |_| {}),
    )
}

/// The tag of the button whose text is `label`.
fn button<'a>(html: &'a str, label: &str) -> Option<&'a str> {
    let at = html.find(&format!("{label}<"))?;
    let start = html[..at].rfind("<button")?;
    Some(&html[start..at])
}

fn has(html: &str, texts: &[&str]) {
    for text in texts {
        assert!(html.contains(text), "{text:?} is not on the page");
    }
}

#[test]
fn a_canary_that_waits_says_its_step_its_weights_and_its_versions() {
    let html = overview("rollout-canary", canary(), Some(canary_runs()));
    has(
        &html,
        &[
            "En pause à l'étape 5 sur 8 depuis 12m",
            "le Rollout n'avancera pas sans une promotion",
            "La version 13 reçoit 20 % du trafic",
            "Poids voulu <b>20 %</b>",
            "Poids réel <b>20 %</b>",
            "registry.example.com/shop/checkout-api:2.15.0",
            "2 Pods prêts sur 2",
            "8 Pods prêts sur 8",
            "version 12",
            "Analyses<span class=\"c\">2</span>",
            "en continu · 7 mesures",
            "Trafic réparti par",
            "Deployment checkout-api",
        ],
    );
    assert_eq!(html.matches("class=\"arx-step done\"").count(), 4);
    assert_eq!(html.matches("class=\"arx-step now\"").count(), 1);
    assert_eq!(html.matches("class=\"arx-step next\"").count(), 4);
    assert_eq!(html.matches("aria-current=\"step\"").count(), 1);
    // On its line: the two orders of the moment. The other ones are in the menu.
    assert!(button(&html, "Promouvoir…").is_some());
    assert!(button(&html, "Abandonner…").is_some());
    assert!(button(&html, "Promouvoir jusqu'au bout…").is_none());
}

/// The word follows the Pods that are ready, not all of them.
#[test]
fn the_ready_pods_of_a_version_agree_with_their_number() {
    let coming = |step: Option<u32>, ready: u32| {
        let mut depth = canary();
        depth.why = Some(Why::Pods {
            step,
            ready,
            pods: 3,
        });
        depth.versions[0].pod_count = 3;
        depth.versions[0].ready = ready;
        overview("rollout-coming", depth, None)
    };
    has(
        &coming(None, 1),
        &[
            "1 Pod prêt sur 3",
            "Les Pods de la nouvelle version arrivent : 1 prêt sur 3.",
        ],
    );
    has(
        &coming(Some(5), 0),
        &[
            "0 Pod prêt sur 3",
            "Étape 5 sur 8 : les Pods de la nouvelle version arrivent, 0 prêt sur 3.",
        ],
    );
    has(
        &coming(Some(5), 2),
        &["2 Pods prêts sur 3", "arrivent, 2 prêts sur 3."],
    );
}

#[test]
fn an_aborted_canary_says_where_and_why_and_how_to_go_on() {
    let html = overview("rollout-aborted", aborted(), Some(aborted_runs()));
    has(
        &html,
        &[
            "Abandonné à l'étape 7 sur 8 il y a 26m : l'analyse success-rate a échoué.",
            "Tout le trafic est revenu sur la version stable.",
            "RolloutAborted: Rollout aborted update to revision 13",
            "Voir l'analyse",
            "Aucun Pod",
            "étape 7 · 3 mesures en échec sur 5, limite : 2",
        ],
    );
    assert_eq!(html.matches("class=\"arx-step stop\"").count(), 1);
    assert_eq!(html.matches("class=\"arx-step done\"").count(), 6);
    assert!(button(&html, "Réessayer…").is_some());
    assert!(button(&html, "Promouvoir…").is_none());
}

/// The aborted canary, opened from the list that holds its row.
fn from_its_list() -> Fixture {
    let mut fixture = rollouts::fixture(aborted(), Some(aborted_runs()));
    let column = |name: &str| ColumnDef {
        name: name.to_string(),
        column_type: ColumnType::String,
        format: String::new(),
        priority: 0,
    };
    let mut list = KindView::closed();
    if let Kind::Resource(id) = rollout().kind {
        list.kind = Some(id);
    }
    list.columns = vec![column("Name"), column("Phase")];
    list.primary_columns = 2;
    list.table.unfiltered_count = 1;
    list.table.rows.push_back_mut(GenericRow {
        key: rollout(),
        uid: None,
        resource_version: None,
        primary_cells: 2,
        cells: vec![
            CellValue::Text("checkout-api".to_string()),
            CellValue::Text("Degraded".to_string()),
        ],
        created_at: None,
        deleting_at: None,
        severity: Severity::Failing,
        marks: Default::default(),
        labels: Vec::new(),
        owners: Vec::new(),
        volume: None,
        meters: Default::default(),
        deleted: false,
    });
    fixture.kind_view = Arc::new(list);
    fixture
}

#[test]
fn the_line_of_facts_says_how_the_rollout_goes_on_every_tab() {
    for tab in [DetailTab::Overview, DetailTab::Yaml] {
        let name = format!("rollout-from-its-list-{tab:?}").to_lowercase();
        let html = page(&name, from_its_list(), on(rollout(), tab, |_| {}));
        let facts = html.split("class=\"ometa\"").nth(1).expect("its facts");
        let facts = facts.split("role=\"tablist\"").next().expect("the facts");
        assert!(facts.contains("Degraded"), "{tab:?}: {facts}");
    }
}

/// It is a field like the others, and no kind of these two has other key fields.
#[test]
fn the_api_version_is_with_the_properties() {
    let of_a_set = set("application-set-api", by_steps(), DetailTab::Overview);
    for html in [overview("rollout-api", healthy(), None), of_a_set] {
        let (before, after) = html.split_once(">Propriétés<").expect("the properties");
        assert!(!before.contains("Version d'API"));
        assert_eq!(after.matches(">Version d'API<").count(), 1);
        assert_eq!(after.matches("argoproj.io/v1alpha1").count(), 1);
        assert!(!html.contains("<dl class=\"kv\"></dl>"));
    }
}

#[test]
fn a_blue_green_has_no_steps() {
    let html = overview("rollout-blue-green", blue_green(), Some(blue_green_runs()));
    has(
        &html,
        &[
            "La version 8 est prête en preview depuis 4m",
            "Aucun trafic ne lui arrive encore",
            "<b>Preview</b>",
            "<b>Active</b>",
            "avant la promotion",
            "Blue-green",
        ],
    );
    assert!(!html.contains("arx-stairs") && !html.contains("Poids voulu"));
}

#[test]
fn a_healthy_rollout_has_no_sentence_and_waits_for_nothing() {
    let calm = RolloutDepth {
        has_analyses: false,
        ..healthy()
    };
    let html = overview("rollout-healthy", calm.clone(), None);
    assert!(!html.contains("arx-banner"));
    assert_eq!(html.matches("class=\"arx-step done\"").count(), 9);
    assert!(!html.contains("Lecture des analyses"));
    let html = analyses("rollout-analyses-none", calm, None, None);
    has(&html, &["Ce Rollout n'a pas d'analyse."]);
}

#[test]
fn the_share_of_the_pods_is_called_so() {
    let by_pods = RolloutDepth {
        by_pods: true,
        router: None,
        ..canary()
    };
    let html = overview("rollout-by-pods", by_pods, None);
    has(
        &html,
        &[
            "La version 13 a 20 % des Pods. Sans routeur de trafic",
            "<span>des Pods</span>",
            "le nombre de Pods",
            "Lecture des analyses…",
        ],
    );
    assert!(!html.contains("<span>du trafic</span>"));
}

#[test]
fn the_analyses_say_which_metric_failed_and_never_a_value() {
    let html = analyses("rollout-analyses", aborted(), Some(aborted_runs()), None);
    has(
        &html,
        &[
            "checkout-api-7c9d5b6f48-13-6",
            "prometheus",
            "3 mesures en échec sur 5, limite : 2",
            "assessed Failed due to failed (3) > failureLimit (2)",
            "Les valeurs mesurées et les arguments ne sont pas affichés",
        ],
    );
    assert_eq!(html.matches("class=\"arx-m bad\"").count(), 3);
    assert_eq!(html.matches("class=\"arx-item on\"").count(), 1);
    // The metric that failed is before the one that passed.
    let panel = &html[html.find("arx-one").expect("the panel")..];
    assert!(panel.find("success-rate") < panel.find("latency"));
    let other = analyses(
        "rollout-analyses-other",
        aborted(),
        Some(aborted_runs()),
        Some("checkout-api-7c9d5b6f48-13-2"),
    );
    assert!(!other.contains("class=\"arx-m bad\""));
    let none = RolloutRuns {
        refused: Some(RunsRefused {
            code: Code::WriteForbidden,
            params: Default::default(),
        }),
        ..RolloutRuns::default()
    };
    let refused = analyses("rollout-analyses-refused", canary(), Some(none), None);
    assert!(!refused.contains("arx-list") && refused.contains("ag-state"));
}

fn popup(name: &str, order: RolloutOrder, facts: Option<RolloutFacts>) -> String {
    let mut fixture = rollouts::fixture(canary(), Some(canary_runs()));
    fixture.data.protected.confirmation = Some(Box::new(order_confirmation(31, order, facts)));
    let ui = popup_open(on(rollout(), DetailTab::Overview, |_| {}), 31);
    let html = page(name, fixture, ui);
    html[html.find("protected-confirm").expect("the popup")..].to_string()
}

#[test]
fn the_popup_says_the_step_the_traffic_and_what_comes_next() {
    let html = popup(
        "rollout-popup-promote",
        RolloutOrder::Promote,
        Some(promote_facts()),
    );
    has(
        &html,
        &[
            "Promouvoir d'une étape : Rollout checkout-api",
            "<code class=\"before\">12</code>",
            "<code class=\"before\">5</code>",
            "sur 8",
            "<code class=\"before\">20 %</code>",
            "<code class=\"after\">50 %</code>",
            "La nouvelle version recevra 50 % du trafic",
            "Le Rollout ira ensuite jusqu'au bout",
        ],
    );
    let rows = html.matches("recap-row").count();
    let reading = popup("rollout-popup-reading", RolloutOrder::Promote, None);
    has(&reading, &["Lecture du Rollout…"]);
    assert_eq!(reading.matches("recap-row").count(), rows, "nothing moves");

    let facts = RolloutFacts {
        step: None,
        weight: Some((20, 0)),
        ..promote_facts()
    };
    let html = popup("rollout-popup-abort", RolloutOrder::Abort, Some(facts));
    has(
        &html,
        &[
            "Abandonner la mise à jour",
            "Tout le trafic revient sur la version stable.",
            "Le manifeste ne change pas",
        ],
    );
    let facts = RolloutFacts {
        step: Some(StepChange {
            from: Some(5),
            to: None,
            count: 8,
        }),
        weight: Some((20, 100)),
        skips_analyses: true,
        ..promote_facts()
    };
    let html = popup("rollout-popup-full", RolloutOrder::PromoteFull, Some(facts));
    has(
        &html,
        &[
            "<code class=\"after\">fin</code>",
            "plus rien ne vérifiera cette version",
        ],
    );
}

#[test]
fn an_application_set_that_fails_says_why_and_what_stays() {
    let html = set("application-set-failing", failing(), DetailTab::Overview);
    has(
        &html,
        &[
            "Argo CD n'arrive pas à lire le générateur git",
            "4 Applications déjà créées restent comme elles étaient.",
            "authentication required",
            "Copier le message",
            "Applications<span class=\"c\">4</span>",
            "<b>git</b>",
            "chemins tenants/* · révision main",
            "créer, modifier, supprimer",
        ],
    );
    assert_eq!(html.matches("class=\"ag-few-row\"").count(), 4);
    assert!(button(&html, "tenant-nova").is_some_and(|tag| tag.contains("rlink")));
    // Without any, the page says it once.
    let nothing = ApplicationSetDepth {
        applications: Vec::new(),
        ..failing()
    };
    let html = set("application-set-made-none", nothing, DetailTab::Overview);
    assert_eq!(html.matches("Aucune Application n'a").count(), 1);
    has(&html, &["Aucune Application n'a été créée."]);
}

#[test]
fn an_empty_application_set_is_not_an_error() {
    let empty = ApplicationSetDepth {
        why: Some(SetWhy::Empty),
        reason: None,
        message: None,
        applications: Vec::new(),
        ..failing()
    };
    let html = set("application-set-empty", empty.clone(), DetailTab::Overview);
    has(
        &html,
        &[
            "Les générateurs ne trouvent rien",
            "Aucune Application n'a été créée.",
        ],
    );
    assert!(!html.contains("Copier le message"));
    let old = ApplicationSetDepth {
        why: None,
        listed: false,
        ..empty
    };
    let html = set("application-set-not-listed", old, DetailTab::Applications);
    has(&html, &["à partir de la version 2.12"]);
}

#[test]
fn the_applications_are_shown_by_step() {
    let html = set("application-set-steps", by_steps(), DetailTab::Applications);
    has(
        &html,
        &[
            "L'étape 2 attend l'étape 1.",
            "Pas encore Healthy : tenant-nova.",
            "Étape 1",
            "env in (staging) · 2 Applications",
            "env in (prod) · 2 Applications · 1 à la fois",
            "Dans aucune étape",
            "Argo CD ne les synchronisera pas",
        ],
    );
    assert_eq!(html.matches("class=\"aps-stage\"").count(), 3);
    assert_eq!(html.matches("class=\"row ag-grid aps-grid").count(), 5);
    // A flat list without steps, and only the rows in view.
    let many = ApplicationSetDepth {
        applications: (0..1_000)
            .map(|index| made(&format!("tenant-{index:04}"), "Synced", "Healthy"))
            .collect(),
        ..failing()
    };
    let ui = on(application_set(), DetailTab::Applications, |argo| {
        argo.made_at = Scrolled {
            top: 34.0 * 500.0,
            height: 640.0,
        };
    });
    let html = page("application-set-many", sets::fixture(many), ui);
    assert!(html.contains("tenant-0500") && !html.contains("tenant-0000"));
    assert!(html.matches("class=\"row ag-grid").count() < 60);
    assert!(!html.contains("aps-stage"));
}

/// The Application under the keyboard cursor was deleted: the first one is highlighted, the
/// one Enter opens.
#[test]
fn an_application_the_set_deleted_leaves_the_highlight_on_the_first_one() {
    for made in [None, Some((Some("argocd".to_string()), "gone".to_string()))] {
        let ui = on(application_set(), DetailTab::Applications, |argo| {
            argo.made = made.clone();
        });
        let html = page("application-set-gone", sets::fixture(by_steps()), ui);
        let rows: Vec<bool> = html
            .split("class=\"row ag-grid aps-grid")
            .skip(1)
            .map(|row| row[..row.find('>').expect("its tag")].contains(" sel\""))
            .collect();
        assert_eq!(rows, [true, false, false, false, false], "{made:?}");
    }
}

#[test]
fn every_other_state_has_its_page() {
    let html = overview(
        "rollout-invalid",
        RolloutDepth {
            why: Some(Why::InvalidSpec),
            phase: kd_api::argo_rollout::RolloutPhase::Degraded,
            message: Some("InvalidSpec: The Rollout \"checkout-api\" is invalid".to_string()),
            ..canary()
        },
        None,
    );
    has(&html, &["Argo Rollouts refuse ce manifeste", "is invalid"]);
}
