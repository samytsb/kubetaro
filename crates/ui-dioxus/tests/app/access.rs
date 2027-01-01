//! The page "Access rights" on screen, rendered headless with dioxus-ssr: who has a right,
//! the rights of an account, an answer that misses something, the free question, its
//! popovers and the links that lead to it (Q1 to Q8 of `docs/behaviour.md`).
//!
//! With `KD_DIOXUS_DUMP_DIR` the pages are written, in both lights.

use dioxus::prelude::*;
use kd_api::access::{
    AccessAnswer, AccessQuestion, AccessReport, Account, HolderList, RbacList, WhoAnswer,
};
use kd_api::detail::{DetailSummary, DetailTab};
use kd_api::resources::ResourceId;
use kd_api::{Kind, ObjectKey};
use kd_catalog::{Catalog, Locale};
use kd_tokens::room::Light;
use kd_ui_dioxus::access::{self, AccessMenu, AccessTab, AccessUi, Asked, Field, Line};
use kd_ui_dioxus::fixture::access::{
    access_fixture, access_ui, account_answer, account_query, account_report, account_ui, held,
    holder, incomplete_report, kinds, refused, report, source, who_answer, who_query, who_report,
};
use kd_ui_dioxus::fixture::fleet::dump_page_at;
use kd_ui_dioxus::fixture::{detail_fixture, detail_pod, detail_ui, pod_detail};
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

/// Renders the page twice, as the clock does each second.
fn render_in(
    name: &str,
    fixture: Fixture,
    mut ui: UiState,
    locale: Locale,
    window: WindowSize,
) -> String {
    let catalog = Catalog::french_utc().with_locale(locale);
    ui.window = window;
    ui.language = locale;
    let context = AppContext {
        source: Source::fixture(fixture),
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
    assert!(!html.contains("rights."), "{name} shows the key of a text");
    dump_page_at(name, &html, &catalog, window);
    html
}

/// The page `name` in French, in both lights, with plain spaces.
fn page(name: &str, report: &AccessReport, ui: &UiState) -> String {
    let fixture = || access_fixture(report.clone());
    let mut night = ui.clone();
    night.light.system = Light::Night;
    let dark = format!("{name}-night");
    render_in(&dark, fixture(), night, Locale::Fr, WINDOW);
    render_in(name, fixture(), ui.clone(), Locale::Fr, WINDOW).replace(['\u{a0}', '\u{202f}'], " ")
}

/// The text of `html` without its tags, one space between the pieces.
fn text(html: &str) -> String {
    let mut out = String::new();
    let mut tag = false;
    for char in html.chars() {
        match char {
            '<' => {
                tag = true;
                out.push(' ');
            }
            '>' => tag = false,
            _ if !tag => out.push(char),
            _ => {}
        }
    }
    let out = out.replace("&#39;", "'").replace("&#38;", "&");
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The page itself, without the frame around it.
fn center(html: &str) -> &str {
    let start = html.find("<main").expect("the page");
    let end = html[start..].find("</main>").expect("its end");
    &html[start..start + end]
}

fn in_order(text: &str, parts: &[&str]) {
    let mut last = 0;
    for part in parts {
        let at = text[last..]
            .find(part)
            .unwrap_or_else(|| panic!("{part:?} missing or out of order in {}", &text[last..]));
        last += at + part.len();
    }
}

#[test]
fn who_can_read_the_secrets_of_a_namespace_and_what_gives_it() {
    let html = page("access-who", &who_report(), &access_ui());
    let page = center(&html);
    in_order(
        &text(page),
        &[
            "Namespace payments",
            "Lire les Secrets",
            "Ouvrir un shell",
            "Supprimer",
            "Changer les droits",
            "Tout faire",
            "Autre…",
            "Lu à 14:06",
            "4 personnes ou groupes et 3 ServiceAccounts peuvent lire les Secrets de payments",
            "Compte Verbes Où Rôle Binding",
            "Personnes et groupes 4",
            "sre get list watch partout ClusterRole cluster-admin sre-admin",
            "alice@example.com",
            "payments-devs get list watch payments ClusterRole edit payments-devs-edit et 1 autre",
            "bob@example.com get payments Role support support-bob",
            "ServiceAccounts 3",
            "argocd / argocd-application-controller",
            "payments / api , seulement db et stripe-keys get payments Role api-secrets api-secrets",
            "Par un Pod, 5 comptes : créer des Pods ou y ouvrir un shell permet d'atteindre ces Secrets",
            "Comptes de Kubernetes, 12 : ceux du control plane",
            "Seul le RBAC est lu",
            "Le cluster ne connaît pas les membres d'un groupe",
            "system:masters",
        ],
    );
    assert!(!text(page).contains("Réponse incomplète"));
    assert!(!text(page).contains("system:controller"), "folded");
    // The bar: the title, the two questions, the entry of the sidebar.
    in_order(
        &text(&html),
        &["Droits d'accès", "Qui a ce droit", "Les droits d'un compte"],
    );
    let sidebar = &html[html.find("<nav").expect("the sidebar")..];
    in_order(&text(sidebar), &["Contrôle d'accès", "Droits d'accès"]);
}

#[test]
fn an_unfolded_row_says_each_right_and_a_folded_line_its_accounts() {
    let mut ui = access_ui();
    ui.access.unfolded = [
        "rgt-people-Group-/payments-devs".to_string(),
        "rgt-fold-by-pod".to_string(),
        "rgt-fold-kubernetes".to_string(),
    ]
    .into();
    ui.access.selected = Some("rgt-people-Group-/payments-devs#1".to_string());
    let html = page("access-unfolded", &who_report(), &ui);
    in_order(
        &text(center(&html)),
        &[
            "payments-devs get list watch",
            "Secrets get list watch payments ClusterRole edit payments-devs-edit",
            "Secrets get list watch payments Role debug payments-devs-debug",
            "Par un Pod, 5 comptes",
            "payments / ci",
            "Comptes de Kubernetes, 12",
            "system:controller:controller-1",
        ],
    );
    let current = html.find("rgt-row in on").expect("the row of the keyboard");
    assert!(html[current..].contains("payments-devs-debug"));
}

#[test]
fn the_rights_of_an_account_start_with_the_sensitive_ones() {
    let html = page("access-account", &account_report(), &account_ui());
    let page = center(&html);
    in_order(
        &text(page),
        &[
            "ServiceAccount payments / api",
            "Lu à 14:06",
            "Dans payments, api peut lire 2 Secrets, ouvrir un shell dans les Pods et créer des Pods",
            "Utilisé par 3 Pods",
            "Dans les groupes system:serviceaccounts",
            "Droit Verbes Où Rôle Binding",
            "Droits sensibles 3",
            "Lire les Secrets , seulement db et stripe-keys get payments Role api-secrets",
            "Ouvrir un shell dans les Pods create payments Role api-jobs",
            "Créer des Pods avec des Jobs create payments",
            "Qui crée des Pods, ou y ouvre un shell, atteint aussi les Secrets",
            "Supprimer 1",
            "Jobs delete",
            "Modifier 2",
            "Jobs patch",
            "Leases create update",
            "Lire 2",
            "Pods, Deployments, Services, ConfigMaps et 9 autres get list watch",
            "Nodes get list partout ClusterRole node-reader api-nodes et 1 autre",
            "Ce que tout compte connecté peut faire : 2 droits",
            "1 binding ne donne rien : le rôle n'existe pas",
            "Seul le RBAC est lu",
        ],
    );
    // The rights of an account hold wherever they are given: no namespace to pick.
    assert!(!text(page).contains("Namespace"));
}

#[test]
fn an_unfolded_right_says_all_its_resources_and_all_its_bindings() {
    let mut ui = account_ui();
    let report = account_report();
    let folded = access::page(&Catalog::french_utc(), &kinds(), &report, &ui.access);
    let lines = folded.expect("the rights").lines.into_iter();
    ui.access.unfolded = lines
        .filter_map(|line| match line {
            Line::Row(row) if row.open == Some(false) => Some(row.id),
            _ => None,
        })
        .chain(["rgt-fold-everybody", "rgt-fold-without-role"].map(str::to_string))
        .collect();
    let html = page("access-account-unfolded", &report, &ui);
    in_order(
        &text(center(&html)),
        &[
            "Pods, Deployments, Services, ConfigMaps et 9 autres",
            "StatefulSets, DaemonSets",
            "ServiceAccounts",
            "Nodes get list partout",
            "api-nodes",
            "monitoring-nodes",
            "Ce que tout compte connecté peut faire",
            "/api/*",
            "1 binding ne donne rien",
            "api-old",
        ],
    );
}

/// What the account may not list is said, with the command that checks it, and the sentence
/// never says "nobody".
#[test]
fn an_answer_that_misses_something_says_so() {
    let html = page("access-incomplete", &incomplete_report(), &access_ui());
    in_order(
        &text(center(&html)),
        &[
            "Réponse incomplète",
            "kind-admin",
            "ClusterRoleBindings",
            ": des droits donnés partout peuvent manquer.",
            "kubectl auth can-i list clusterrolebindings.rbac.authorization.k8s.io --all-namespaces",
            "Copier",
            "Au moins 2 personnes ou groupes et 1 ServiceAccount peuvent lire les Secrets de payments",
        ],
    );
    let empty = |gaps| AccessReport {
        gaps,
        ..report(
            who_query(AccessQuestion::Everything),
            AccessAnswer::Who(WhoAnswer {
                people: HolderList::default(),
                service_accounts: HolderList::default(),
                by_pod: HolderList::default(),
                kubernetes: HolderList::default(),
            }),
        )
    };
    let mut ui = access_ui();
    ui.access.asked = Asked::Everything;
    let gaps = RbacList::ALL.map(|list| refused(list, "dev", &[])).to_vec();
    let html = page("access-refused", &empty(gaps), &ui);
    let said = text(center(&html));
    assert!(!said.contains("Personne"), "{said}");
    in_order(
        &said,
        &[
            "Réponse incomplète",
            "Aucun compte trouvé qui peut tout faire dans payments, mais la réponse est incomplète",
        ],
    );
    // "Lu à" is the moment of an answer: when nothing could be read, the page was only tried.
    assert!(
        said.contains("Essayé à") && !said.contains("Lu à"),
        "{said}"
    );
    let half = RbacList::ALL[1..].iter();
    let half = half.map(|list| refused(*list, "dev", &[])).collect();
    let said = text(center(&page("access-half", &empty(half), &ui)));
    assert!(
        said.contains("Lu à") && !said.contains("Essayé à"),
        "{said}"
    );
    let html = page("access-nobody", &empty(Vec::new()), &ui);
    let said = text(center(&html));
    in_order(
        &said,
        &[
            "Personne ne peut tout faire dans payments",
            "Seul le RBAC est lu",
        ],
    );
    assert!(!said.contains("Verbes"), "no table without a row");
}

#[test]
fn the_free_question_has_a_verb_and_a_resource() {
    let asked = |resource: &str, namespaced| {
        who_query(AccessQuestion::Other(kd_api::access::AccessRight {
            verb: "delete".to_string(),
            on: kd_api::access::AccessTarget::Resource {
                group: if namespaced { "networking.k8s.io" } else { "" }.to_string(),
                resource: resource.to_string(),
                namespaced,
            },
        }))
    };
    let delete = |resource: &str| {
        let mut answer = who_answer();
        answer.people.rows.truncate(1);
        answer.people.rows[0] = holder(
            Account::group("sre"),
            &[held(resource, &["delete"])],
            "",
            &[],
            &[source("sre-admin", "cluster-admin")],
        );
        answer.people.total = 1;
        answer.service_accounts = HolderList::default();
        answer.by_pod = HolderList::default();
        AccessAnswer::Who(answer)
    };
    let mut ui = access_ui();
    ui.access.asked = Asked::Other;
    ui.access.verb = "delete".to_string();
    ui.access.resource = "ingresses".to_string();
    let answer = report(
        asked("ingresses", true),
        delete("ingresses.networking.k8s.io"),
    );
    let html = page("access-other", &answer, &ui);
    in_order(
        &text(center(&html)),
        &[
            "Verbe delete",
            "Ressource ingresses",
            "1 personne ou groupe peut supprimer des Ingresses dans payments",
            "sre delete partout",
        ],
    );
    // A resource without namespaces, then one the cluster does not serve.
    ui.access.resource = "nodes".to_string();
    let answer = report(asked("nodes", false), delete("nodes"));
    let html = page("access-other-nodes", &answer, &ui);
    in_order(
        &text(center(&html)),
        &["1 personne ou groupe peut supprimer des Nodes Compte"],
    );
    ui.access.resource = "widgets".to_string();
    let answer = report(asked("widgets", true), delete("widgets"));
    let html = page("access-other-unknown", &answer, &ui);
    in_order(
        &text(center(&html)),
        &[
            "peut supprimer widgets",
            "widgets n'est pas une ressource que l'app connaît",
        ],
    );
}

#[test]
fn a_popover_offers_what_the_cluster_knows_and_what_is_written() {
    let open = |mut ui: UiState, field, query: &str, cursor| {
        ui.access.menu = Some(AccessMenu {
            field,
            query: query.to_string(),
            cursor,
        });
        ui
    };
    let html = page(
        "access-pick-account",
        &account_report(),
        &open(account_ui(), Field::Account, "", 0),
    );
    in_order(
        &text(center(&html)),
        &[
            "Vous",
            "kind-admin",
            "payments-devs Groupe",
            "alice@example.com Utilisateur",
            "payments / api ServiceAccount",
        ],
    );
    let html = page(
        "access-pick-written",
        &account_report(),
        &open(account_ui(), Field::Account, "payments/x", 1),
    );
    in_order(
        &text(center(&html)),
        &[
            "payments / x ServiceAccount",
            "payments/x Utilisateur",
            "payments/x Groupe",
        ],
    );
    let mut other = access_ui();
    other.access.asked = Asked::Other;
    let html = page(
        "access-pick-resource",
        &who_report(),
        &open(other, Field::Resource, "pod", 1),
    );
    in_order(&text(center(&html)), &["pods", "pods/exec", "pods/log"]);
}

#[test]
fn a_user_has_the_groups_the_page_was_given() {
    let mut ui = account_ui();
    ui.access.account = Some(Account::user("alice@example.com"));
    ui.access.groups = vec!["sre".to_string()];
    let mut answer = account_answer();
    answer.groups = vec!["sre".to_string(), "system:authenticated".to_string()];
    for source in &mut answer.rows[0].sources {
        source.group = Some("sre".to_string());
    }
    let query = kd_api::access::AccessQuery::Account {
        account: Account::user("alice@example.com"),
        groups: vec!["sre".to_string()],
    };
    let html = page(
        "access-user",
        &report(query, AccessAnswer::Account(answer)),
        &ui,
    );
    let said = text(center(&html));
    in_order(
        &said,
        &[
            "Utilisateur alice@example.com",
            "Ses groupes sre",
            "par le groupe sre",
            "Le cluster ne connaît pas les groupes d'un utilisateur",
        ],
    );
    assert!(!said.contains("Utilisé par"), "a user runs no Pod");
}

/// The API server did not say who the user is: the second tab says what to do.
#[test]
fn the_second_tab_asks_for_an_account_when_the_user_is_not_known() {
    let mut unknown = who_report();
    unknown.you = None;
    let mut ui = account_ui();
    ui.access.account = None;
    let html = page("access-choose", &unknown, &ui);
    in_order(
        &text(center(&html)),
        &[
            "Compte à choisir",
            "Choisissez un compte pour voir ses droits",
        ],
    );
    assert!(!center(&html).contains("skeleton"));
}

#[test]
fn the_page_waits_without_a_false_answer() {
    let mut waiting = who_report();
    waiting.reading = true;
    waiting.read_at = None;
    waiting.answer = None;
    let html = page("access-waiting", &waiting, &access_ui());
    let page = center(&html);
    assert!(page.contains("rgt-wait"));
    assert!(text(page).contains("Lecture des rôles…"));
    assert!(!text(page).contains("Personne ne"));
}

/// Every language, a small window, and five hundred accounts.
#[test]
fn it_holds_in_a_small_window_in_every_language_and_with_many_rows() {
    let mut other = access_ui();
    other.access.asked = Asked::Other;
    other.access.resource = "horizontalpodautoscalers.autoscaling".to_string();
    other.access.menu = Some(AccessMenu {
        field: Field::Resource,
        query: String::new(),
        cursor: 0,
    });
    for locale in Locale::ALL {
        for (name, report, ui) in [
            ("access-other", who_report(), other.clone()),
            ("access-who", who_report(), access_ui()),
            ("access-account", account_report(), account_ui()),
            ("access-incomplete", incomplete_report(), access_ui()),
        ] {
            render_in(
                &format!("{name}-small-{locale}"),
                access_fixture(report),
                ui,
                locale,
                SMALL,
            );
        }
    }
    let mut answer = who_answer();
    answer.people.rows = (0..500)
        .map(|index| {
            holder(
                Account::user(format!("person-{index}@example.com")),
                &[held("secrets", &["get", "list", "watch"])],
                "payments",
                &[],
                &[source("payments/everyone", "payments/reader")],
            )
        })
        .collect();
    answer.people.total = 1_234;
    let many = report(
        who_query(AccessQuestion::ReadSecrets),
        AccessAnswer::Who(answer),
    );
    let html = page("access-many", &many, &access_ui());
    in_order(
        &text(center(&html)),
        &[
            "1 234 personnes ou groupes et 3 ServiceAccounts",
            "person-499@example.com",
            "734 autres ne sont pas affichés",
        ],
    );
}

/// "Its rights": at the end of the line of its ServiceAccount in the detail of a Pod, on top
/// of the detail of a ServiceAccount, nowhere else.
#[test]
fn the_detail_of_a_pod_and_of_a_service_account_lead_to_its_rights() {
    let with_kinds = |detail| {
        let mut fixture = detail_fixture(detail);
        fixture.kinds = std::sync::Arc::new(kinds());
        fixture
    };
    let html = render_in(
        "access-link-pod",
        with_kinds(pod_detail()),
        detail_ui(detail_pod(), DetailTab::Overview),
        Locale::Fr,
        WINDOW,
    );
    in_order(&text(&html), &["Liés", "ServiceAccount api Ses droits"]);
    assert_eq!(html.matches("Ses droits").count(), 1);
    assert!(html.contains("Ce que le ServiceAccount api peut faire"));

    let key = ObjectKey::namespaced(
        Kind::Resource(ResourceId::of("", "serviceaccounts")),
        "payments",
        "api",
    );
    let mut detail = pod_detail();
    detail.key = key.clone();
    detail.summary = DetailSummary::Other;
    let mut ui = detail_ui(key, DetailTab::Overview);
    ui.screen = Screen::Kind(ResourceId::of("", "serviceaccounts"));
    let html = render_in("access-link", with_kinds(detail), ui, Locale::Fr, WINDOW);
    // In the box of the first buttons of a detail, which has their place under the tabs.
    assert!(
        html.contains("class=\"inc-links\"><button class=\"full-why rgt-its\""),
        "{html}"
    );
}

/// The first tab again after an account: its question is the one it had.
#[test]
fn the_other_tab_keeps_its_question() {
    let ui = UiState {
        access: AccessUi {
            tab: AccessTab::Who,
            ..account_ui().access
        },
        ..account_ui()
    };
    // The last answer is about the other tab: nothing false is shown while the new one comes.
    let html = page("access-other-tab", &account_report(), &ui);
    assert!(center(&html).contains("rgt-wait"));
    assert_eq!(account_report().query, account_query());
}

/// What a screen reader has of `html`: its text, with nothing put between two pieces.
fn read(html: &str) -> String {
    let pieces = html.split('<');
    let pieces = pieces.map(|piece| piece.split_once('>').map_or(piece, |(_, text)| text));
    let text = pieces.collect::<String>();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The title of what is missing and the first reason are two pieces of one line.
#[test]
fn the_title_of_what_is_missing_ends_before_the_reason() {
    let html = page("access-read", &incomplete_report(), &access_ui());
    let page = read(center(&html));
    assert!(page.contains("Réponse incomplète kind-admin"), "{page}");
}
