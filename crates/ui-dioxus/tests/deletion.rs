//! The "Pourquoi ?" of an object that is being deleted on screen, rendered headless with
//! dioxus-ssr in French: a claim, two Namespaces, an Application and a Pod, their sections and
//! commands, the two popups, the tab and its dot, the keys. With `KD_DIOXUS_DUMP_DIR` the pages
//! are written, in both lights.

use dioxus::prelude::*;
use kd_api::deletion::{BlockKind, Deletion, DeletionState};
use kd_api::detail::{DetailStatus, DetailSummary, DetailTab};
use kd_api::issues::{IssueArea, IssueReason, IssueSeverity};
use kd_api::protected::ConfirmationRequest;
use kd_api::resources::cert_manager::ChainRead;
use kd_api::rows::{ReadyCount, Severity};
use kd_api::view::TableId;
use kd_api::{Command, Kind, ObjectKey};
use kd_catalog::{Catalog, Locale};
use kd_tokens::room::Light;
use kd_ui_dioxus::deletion::DeletionData;
use kd_ui_dioxus::fixture::deletion::{
    application_held, claim_held, data, force_confirmation, just_asked, namespace_left,
    namespace_undiscovered, pod_lost, postgres, read, remove_confirmation, remove_facts, serve,
};
use kd_ui_dioxus::fixture::fleet::dump_page_at;
use kd_ui_dioxus::fixture::{NOW, detail_ui, issue, issues_ui, issues_view, resource_detail};
use kd_ui_dioxus::keys::{Effect, open_drawer};
use kd_ui_dioxus::protected::fixture::live_fixture;
use kd_ui_dioxus::source::{Fixture, Source};
use kd_ui_dioxus::state::{Screen, UiState, WindowSize};
use kd_ui_dioxus::ui::{App, AppContext};

const WINDOW: WindowSize = WindowSize {
    width: 1440.0,
    height: 900.0,
};

/// The page `name` in `locale`, drawn twice as the clock does. Written in both modes for a look
/// at it when `KD_DIOXUS_DUMP_DIR` is set. Returned with plain spaces.
fn page_in(name: &str, fixture: Fixture, mut ui: UiState, locale: Locale) -> String {
    // Over the list the object belongs to.
    if let Some(Kind::Resource(id)) = ui.detail.as_ref().map(|detail| detail.key.kind) {
        ui.screen = Screen::Kind(id);
    }
    let source = Source::fixture(fixture);
    let draw = |name: &str, light: Light| {
        let catalog = Catalog::french_utc().with_locale(locale);
        let mut ui = ui.clone();
        ui.window = WINDOW;
        ui.light.system = light;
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
        assert_eq!(dioxus_ssr::render(&dom), html, "{name}, drawn again");
        dump_page_at(name, &html, &catalog, WINDOW);
        html
    };
    draw(&format!("{name}-night"), Light::Night);
    draw(name, Light::Day).replace(['\u{a0}', '\u{202f}'], " ")
}

fn page(name: &str, fixture: Fixture, ui: UiState) -> String {
    page_in(name, fixture, ui, Locale::Fr)
}

/// `text` as the renderer escapes it in a text node.
fn esc(text: &str) -> String {
    text.replace('&', "&#38;").replace('\'', "&#39;")
}

fn in_order(text: &str, parts: &[&str]) {
    let mut last = 0;
    for part in parts {
        let part = esc(part);
        let at = text[last..]
            .find(&part)
            .unwrap_or_else(|| panic!("{part} missing or out of order in {}", &text[last..]));
        last += at + part.len();
    }
}

fn hides(text: &str, parts: &[&str]) {
    for part in parts {
        assert!(!text.contains(&esc(part)), "{part} in {text}");
    }
}

/// The detail of the object of `deletion`, which its metadata says is being deleted; `state`:
/// what the host said, if anything yet.
fn detail(deletion: &Deletion, state: Option<DeletionState>) -> Fixture {
    let mut detail = if deletion.object.kind == Kind::Pod {
        let mut detail = kd_ui_dioxus::fixture::pod_detail();
        detail.key = deletion.object.clone();
        detail.header.name = deletion.object.name.clone();
        detail.header.status = DetailStatus::Pod {
            status: "Terminating".to_string(),
            severity: Severity::Progressing,
            ready: ReadyCount { ready: 0, total: 1 },
            restarts: 0,
        };
        if let DetailSummary::Pod(pod) = &mut detail.summary {
            pod.node = Some("worker-2".to_string());
        }
        detail.events.clear();
        detail
    } else {
        resource_detail(deletion.object.clone(), Vec::new(), None)
    };
    if let DetailSummary::Resource(summary) = &mut detail.summary {
        summary.kind_name = deletion.kind_name.clone();
        summary.api_version = "v1".to_string();
    }
    detail.metadata.deleting_at = Some(deletion.due_at);
    let mut fixture = live_fixture(detail);
    serve(&mut fixture);
    fixture.data.deletion = state.map(|state| DeletionData {
        object: deletion.object.clone(),
        state,
    });
    fixture
}

fn on_why(deletion: &Deletion) -> UiState {
    let mut ui = detail_ui(deletion.object.clone(), DetailTab::Why);
    ui.detail.as_mut().expect("a detail").leaving = true;
    ui.why.toggle_leads(&deletion.object);
    ui
}

/// The chain and its sections, from its first class to the end of the page.
fn chain(html: &str) -> String {
    html[html.find("chain inline").expect("the chain")..].to_string()
}

fn draw(name: &str, deletion: Deletion) -> String {
    let ui = on_why(&deletion);
    let fixture = detail(&deletion, Some(read(deletion.clone())));
    chain(&page(name, fixture, ui))
}

#[test]
fn a_claim_that_a_pod_uses() {
    let html = draw("deletion-claim", claim_held());
    in_order(
        &html,
        &[
            "À surveiller · depuis",
            "Le Pod",
            "postgres-0",
            "utilise encore",
            "data-postgres-0",
            "Cause racine",
            "Pod payments/postgres-0",
            "Suppression demandée",
            "il y a 2d14h",
            "Pourquoi",
            "lu à",
            "Cause racine",
            "Running",
            "payments/postgres-0",
            "Tant qu'il existe, le volume reste",
            "attend la fin de",
            "kubernetes.io/pvc-protection",
            "Garde le volume tant qu'un Pod l'utilise",
            "retenu par",
            "PersistentVolumeClaim",
            "Départ",
            "Terminating",
            "Partira seul dès qu'aucun Pod ne l'utilisera",
            "Finalizer",
            "kubernetes.io/pvc-protection",
            "Retiré par",
            "Kubernetes lui-même (pvc-protection-controller)",
            "À la main",
            "Copier la commande",
            "Retirer ce finalizer…",
            "Ouvrir le Pod",
            "Copier la chaîne",
        ],
    );
    assert!(html.contains("sev warn") && !html.contains("sev crit"));
    hides(
        &html,
        &["Forcer la suppression", "Son rôle", "Autres pistes"],
    );
}

#[test]
fn a_namespace_that_still_holds_objects() {
    let html = draw("deletion-namespace", namespace_left());
    in_order(
        &html,
        &[
            "4 objets restent dans",
            "checkout-old",
            "ExternalSecret",
            "checkout-old/db-credentials",
            "Retenu par externalsecrets.external-secrets.io/externalsecret-cleanup",
            "checkout-old/data-redis-0",
            "checkout-old/redis-0",
            "Sa propre suppression a 3h de retard",
            "+1 autre objet",
            "contient encore",
            "Namespace",
            "Partira seul une fois vide",
            "Ce qui reste",
            "ExternalSecret",
            "2",
            "PersistentVolumeClaim",
            "1",
            "Ouvrir",
        ],
    );
    // The one it keeps in its spec has no section, and nobody is offered to take it away.
    hides(
        &html,
        &["Retirer ce finalizer", "À la main", "namespace-controller"],
    );
}

#[test]
fn a_namespace_an_api_does_not_answer_for() {
    let html = draw("deletion-api", namespace_undiscovered());
    in_order(
        &html,
        &[
            "Critique",
            "L'API",
            "metrics.k8s.io/v1beta1",
            "ne répond pas",
            "APIService v1beta1.metrics.k8s.io",
            "Available: False",
            "Servie par le Service kube-system/metrics-server",
            "MissingEndpoints",
            "have no addresses",
            "attend une réponse de",
            "checkout-old",
        ],
    );
    assert!(html.contains("sev crit"), "{html}");
}

#[test]
fn an_application_whose_controller_does_not_run() {
    let html = draw("deletion-application", application_held());
    in_order(
        &html,
        &[
            "Critique",
            "argocd-application-controller",
            "n'est pas prêt",
            "Cause probable",
            "Pod argocd/argocd-application-controller-0",
            "Cause probable",
            "CrashLoopBackOff",
            "C'est lui qui retire ce finalizer",
            "retiré par",
            "resources-finalizer.argocd.argoproj.io",
            "platform.example.com/audit",
            "Inconnu de l'app",
            "retenu par",
            "Partira seul une fois ses 2 finalizers retirés",
            "argocd-application-controller · 0/1 Pods prêts",
            "Ce que l'Application a déployé resterait dans le cluster",
            "Son domaine, platform.example.com, dit seulement",
            "l'app ne peut pas dire quoi",
        ],
    );
    hides(&html, &["Cause racine", "Autres pistes"]);
    assert_eq!(html.matches("Retirer ce finalizer…").count(), 2);
    // Each command takes its own finalizer.
    assert!(html.contains("/metadata/finalizers/0") && html.contains("/metadata/finalizers/1"));
}

#[test]
fn a_pod_on_a_node_that_does_not_answer() {
    let html = draw("deletion-pod", pod_lost());
    in_order(
        &html,
        &[
            "Le Node",
            "worker-2",
            "ne répond plus",
            "Délai d'arrêt",
            "30s, passé depuis 17m",
            "NotReady",
            "NodeStatusUnknown",
            "Kubelet stopped posting node status.",
            "tourne sur",
            "payments/postgres-0",
            "Ses conteneurs tournent peut-être encore",
            "Forcer la suppression",
            "un StatefulSet pourrait en lancer un second",
            "Forcer la suppression…",
        ],
    );
    assert!(html.contains("kubectl delete pod postgres-0 -n payments"));
}

/// Nothing is late yet: no cause, no severity, no dot, no way to force anything.
#[test]
fn an_object_deleted_a_few_seconds_ago_is_not_stuck() {
    for (name, deletion) in [
        ("deletion-recent", claim_held()),
        ("deletion-recent-pod", pod_lost()),
    ] {
        let html = draw(name, just_asked(deletion));
        in_order(
            &html,
            &[
                "est en cours de suppression",
                "il y a 4s",
                "Rien n'est en retard",
                "2 minutes",
            ],
        );
        hides(
            &html,
            &[
                "Cause racine",
                "Cause probable",
                "À surveiller",
                "Critique",
                "Retirer ce finalizer",
                "Forcer la suppression…",
            ],
        );
    }
}

/// A 403 names the missing right, and the rest is still there.
#[test]
fn a_refused_step_is_a_line_under_the_chain() {
    let mut deletion = namespace_left();
    deletion.unread = vec![
        ChainRead::Forbidden {
            verb: "list".to_string(),
            resource: "externalsecrets.external-secrets.io".to_string(),
        },
        ChainRead::Forbidden {
            verb: "list".to_string(),
            resource: "apiservices.apiregistration.k8s.io".to_string(),
        },
    ];
    let html = draw("deletion-refused", deletion);
    in_order(
        &html,
        &[
            "4 objets restent",
            "list est refusé sur externalsecrets.external-secrets.io",
            "kubectl auth can-i list externalsecrets.external-secrets.io --namespace checkout-old",
            "kubectl auth can-i list apiservices.apiregistration.k8s.io",
        ],
    );
    hides(&html, &["apiservices.apiregistration.k8s.io --namespace"]);
    // Refused at once: the page says it, and asks nothing else.
    let deletion = claim_held();
    let refused = DeletionState::Unread {
        read: ChainRead::Forbidden {
            verb: "get".to_string(),
            resource: "persistentvolumeclaims".to_string(),
        },
    };
    let fixture = detail(&deletion, Some(refused));
    let html = chain(&page("deletion-unread", fixture, on_why(&deletion)));
    in_order(
        &html,
        &["La suppression de", "data-postgres-0", "get est refusé"],
    );
}

/// The tab is there whatever the kind; the dot only for something broken; "Terminating" beside
/// the kind.
#[test]
fn the_tab_shows_for_any_kind_and_its_dot_only_for_what_is_broken() {
    let tabs = |deletion: Deletion, state: Option<DeletionState>| {
        let mut ui = detail_ui(deletion.object.clone(), DetailTab::Overview);
        ui.detail.as_mut().expect("a detail").failing = false;
        let html = page("deletion-tab", detail(&deletion, state), ui);
        let from = html.find("ometa").expect("the facts");
        let end = html.find("role=\"tablist\"").expect("the tabs") + 900;
        html[from..end.min(html.len())].to_string()
    };
    let claim = claim_held();
    let waits = tabs(claim.clone(), Some(read(claim.clone())));
    in_order(&waits, &["Terminating", "Pourquoi"]);
    assert!(!waits.contains("wdot"), "{waits}");
    assert!(tabs(claim, None).contains("Pourquoi"), "before it is read");
    let down = namespace_undiscovered();
    let broken = tabs(down.clone(), Some(read(down)));
    assert!(broken.contains("wdot"), "{broken}");
}

/// The host has not answered, then the object is gone.
#[test]
fn the_page_says_that_it_reads_and_that_the_object_went() {
    let claim = claim_held();
    let reading = page("deletion-reading", detail(&claim, None), on_why(&claim));
    in_order(
        &chain(&reading),
        &[
            "La suppression de",
            "data-postgres-0",
            "Lecture de ce qui le retient…",
        ],
    );
    let fixture = detail(&claim, Some(DeletionState::Gone));
    let gone = chain(&page("deletion-gone", fixture, on_why(&claim)));
    in_order(&gone, &["Cet objet n'existe plus"]);
    hides(&gone, &["Retirer ce finalizer"]);
}

/// The popup `request` over the page of `deletion`.
fn popup(name: &str, deletion: Deletion, request: ConfirmationRequest) -> String {
    let ui = on_why(&deletion);
    let mut fixture = detail(&deletion, Some(read(deletion.clone())));
    fixture.data.protected.confirmation = Some(Box::new(request));
    let html = page(name, fixture, ui);
    html[html.find("protected-confirm").expect("the popup")..].to_string()
}

#[test]
fn the_popup_of_a_finalizer_says_what_stays_behind() {
    let html = popup(
        "deletion-popup",
        application_held(),
        remove_confirmation(7, Some(remove_facts(1))),
    );
    in_order(
        &html,
        &[
            "Retirer un finalizer : Application checkout",
            "Contexte",
            "Objet",
            "argocd/checkout",
            "UID",
            "Finalizer",
            "resources-finalizer.argocd.argoproj.io",
            "Restera",
            "1 autre finalizer : l'objet ne partira pas encore",
            "Ce que l'Application a déployé resterait dans le cluster",
            "Un finalizer retiré ne se remet pas",
            "Annuler",
            "Retirer",
        ],
    );
    assert_eq!(html.matches("ne se remet pas").count(), 1, "{html}");
    assert!(html.contains("class=\"delete-consequences\""), "{html}");
    let last = popup(
        "deletion-popup-last",
        application_held(),
        remove_confirmation(7, Some(remove_facts(0))),
    );
    in_order(
        &last,
        &["Aucun autre finalizer : l'objet disparaît aussitôt"],
    );
    // Nothing is confirmed before the host read the object.
    let reading = popup(
        "deletion-popup-reading",
        application_held(),
        remove_confirmation(7, None),
    );
    in_order(&reading, &["Restera", "…", "Lecture des finalizers…"]);
    let button = &reading[reading.rfind("btn danger").expect("the button")..];
    assert!(button.contains("disabled"), "{button}");
}

#[test]
fn the_popup_of_a_forced_pod_says_its_risk() {
    let html = popup("deletion-popup-force", pod_lost(), force_confirmation(8));
    assert!(html.contains("class=\"delete-consequences\""), "{html}");
    in_order(
        &html,
        &[
            "Forcer la suppression de Pod postgres-0",
            "payments/postgres-0",
            "Le Node worker-2 n'a pas dit que le Pod était arrêté",
            "sur le même disque",
            "Annuler",
            "Forcer la suppression",
        ],
    );
    assert!(html.contains("btn danger"), "{html}");
}

/// The words of every language fit in the page.
#[test]
fn the_page_is_written_in_every_language() {
    for locale in Locale::ALL {
        let deletion = application_held();
        let ui = on_why(&deletion);
        let fixture = detail(&deletion, Some(read(deletion.clone())));
        let html = chain(&page_in(
            &format!("deletion-application-{}", locale.code()),
            fixture,
            ui,
            locale,
        ));
        hides(&html, &["deletion.", "{controller}", "{count}"]);
        assert!(html.contains("argocd/argocd-application-controller-0"));
    }
}

/// `w` on a stuck object of "Problèmes", and "Ouvrir": its "Pourquoi ?" opens whatever its
/// kind, with no chain asked for.
#[test]
fn a_stuck_object_opens_on_its_why() {
    for object in [claim_held().object, namespace_left().object, postgres()] {
        let mut ui = UiState::default();
        let effects = open_drawer(
            &mut ui,
            TableId::Resources,
            object.clone(),
            DetailTab::Why,
            true,
        );
        let detail = ui.detail.as_ref().expect("a detail");
        assert_eq!(detail.tab, DetailTab::Why);
        assert!(detail.tabs().contains(&DetailTab::Why));
        let opens = effects.iter().any(|effect| {
            matches!(effect, Effect::Send { command: Command::OpenDetail { key }, .. } if *key == object)
        });
        assert!(opens, "{effects:?}");
    }
    // The object of a kind that has no "Why?" is not being deleted after all: its Overview.
    let claim = claim_held();
    let mut fixture = detail(&claim, None);
    if let Some(shown) = fixture.data.detail.as_mut() {
        shown.metadata.deleting_at = None;
    }
    let html = page("deletion-none", fixture, on_why(&claim));
    assert!(!html.contains("chain inline"), "{html}");
}

/// "Problèmes": one row among the open issues, whose pane leads to the "Pourquoi ?" of the object.
#[test]
fn a_stuck_object_is_a_row_of_the_issues() {
    let mut fixture = issues_view();
    let claim = claim_held().object;
    let mut stuck = issue(
        "PersistentVolumeClaim",
        claim.clone(),
        IssueReason::StuckDeletion,
        IssueSeverity::NeedsAttention,
        IssueArea::Storage,
        1,
        62 * 60,
    );
    stuck.cause.state = Some("Terminating".to_string());
    stuck.chain = None;
    let list = fixture.data.issues.as_mut().expect("the issues");
    list.open.push(stuck.clone());
    list.counts.needs_attention += 1;
    let mut ui = issues_ui();
    ui.issues.selected = Some(stuck.id.clone());
    let html = page("deletion-issue", fixture, ui);
    let title = "data-postgres-0 reste bloqué en Terminating";
    in_order(&html, &["À surveiller", title]);
    let pane = &html[html.find("ipane").expect("the pane")..];
    in_order(
        pane,
        &[
            "À surveiller",
            title,
            "PersistentVolumeClaim",
            "Terminating",
            "Voir le pourquoi complet",
        ],
    );
}

/// More than three objects fold, and what is not the cause is one line of "Autres pistes".
#[test]
fn many_pods_fold_and_the_other_leads_are_lines() {
    let mut deletion = claim_held();
    if let BlockKind::PodsUseClaim { pods, more } = &mut deletion.blocks[0].what {
        let first = pods[0].clone();
        for index in 1..5 {
            let mut pod = first.clone();
            pod.key = ObjectKey::namespaced(Kind::Pod, "payments", &format!("postgres-{index}"));
            pods.push(pod);
        }
        *more = 2;
    }
    deletion.blocks.extend(namespace_undiscovered().blocks);
    let html = draw("deletion-many", deletion);
    in_order(
        &html,
        &[
            "7 Pods utilisent encore",
            "payments/postgres-0",
            "payments/postgres-2",
            "+4 autres objets",
            "Autres pistes (1)",
            "APIService",
        ],
    );
    let drawn = data(claim_held());
    assert_eq!(drawn.state, read(claim_held()));
    assert!(claim_held().read_at == NOW);
}
