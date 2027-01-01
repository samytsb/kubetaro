//! The page "Who can talk to whom" on screen, rendered headless with dioxus-ssr: a way that is
//! closed, one that is open, an answer the app cannot be sure of, what is around one workload,
//! its popovers and the links that lead to it (E1 to E12 of `docs/behaviour.md`).
//!
//! With `KD_DIOXUS_DUMP_DIR` the pages are written, in both lights.

use dioxus::prelude::*;
use kd_api::detail::{DetailSummary, DetailTab};
use kd_api::resources::cert_manager::ChainRead;
use kd_api::talk::{Sure, TalkAnswer, TalkEnforcer, TalkGap, TalkReport, TalkRule};
use kd_catalog::{Catalog, Locale};
use kd_tokens::room::Light;
use kd_ui_dioxus::fixture::access::kinds;
use kd_ui_dioxus::fixture::fleet::dump_page_at;
use kd_ui_dioxus::fixture::talk::{
    allowed, api, around, blocked, refused, talk_fixture, talk_ui, ui_of, unsure,
};
use kd_ui_dioxus::fixture::{detail_fixture, detail_pod, detail_ui, pod_detail};
use kd_ui_dioxus::source::{Fixture, Source};
use kd_ui_dioxus::state::{Screen, UiState, WindowSize};
use kd_ui_dioxus::talk::{Field, TalkMenu, TalkTab, TalkUi};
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
    assert!(!html.contains("talk."), "{name} shows the key of a text");
    dump_page_at(name, &html, &catalog, window);
    html
}

/// The page `name` in French, in both lights, with plain spaces.
fn page(name: &str, report: &TalkReport, ui: &UiState) -> String {
    let fixture = || talk_fixture(report.clone());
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
fn a_closed_way_says_which_side_stops_it_and_what_misses() {
    let html = page("talk-blocked", &blocked(), &talk_ui());
    in_order(
        &text(center(&html)),
        &[
            "De shop / storefront",
            "Vers payments / api",
            "Port tous",
            "Lu à 14:06",
            "Les NetworkPolicies ne laissent pas storefront joindre api",
            "Une règle le vise presque : elle demande le label tier=front , storefront a tier=web",
            "storefront Deployment, shop, 3 Pods",
            "Il peut sortir aucune policy ne limite sa sortie",
            "Il ne peut pas entrer 2 policies, aucune règle pour lui",
            "api Deployment, payments, 2 Pods",
            "Ce qui peut entrer dans api Une seule règle suffit pour passer",
            "Pods app=storefront , tier=front du namespace shop 8080/TCP tier=web au lieu de front \
             api-ingress",
            "La règle demande storefront a",
            "Namespace shop shop",
            "Label tier=front tier=web",
            "Port de api 8080/TCP http 8080/TCP",
            "du namespace ingress-nginx 8080/TCP autre namespace, autres labels api-ingress",
            "Personne : cette policy n'a pas de règle default-deny",
            "Où storefront peut aller",
            "Partout : aucune NetworkPolicy ne vise la sortie de ces Pods",
            "L'app lit les règles, elle n'envoie rien entre les Pods.",
            "Les NetworkPolicies de Kubernetes sont comptées.",
            "calico-node tourne sur ce cluster : c'est lui qui les applique.",
        ],
    );
    assert!(!text(center(&html)).contains("Réponse incomplète"));
    // One rule only is unfolded.
    assert_eq!(center(&html).matches("tlk-cmp").count(), 1);
    // The bar: the title, the two questions, the entry of the sidebar.
    in_order(
        &text(&html),
        &[
            "Qui peut parler à qui",
            "Entre deux Pods",
            "Autour d'un Pod",
        ],
    );
    let sidebar = &html[html.find("<nav").expect("the sidebar")..];
    in_order(&text(sidebar), &["Réseau", "Qui peut parler à qui"]);
}

#[test]
fn an_open_way_says_its_ports_and_that_the_dns_is_closed() {
    let html = page("talk-allowed", &allowed(), &ui_of(&allowed()));
    in_order(
        &text(center(&html)),
        &[
            "Les NetworkPolicies laissent api joindre postgres, sur le port 5432/TCP seulement",
            "Il peut sortir par api-egress, sur 5432/TCP",
            "Il peut entrer par allow-payments, sur tous les ports",
            "postgres StatefulSet, data, 1 Pod",
            "Le DNS est fermé à api",
            "Aucune règle ne le laisse joindre CoreDNS sur le port 53",
            "Où api peut aller Une seule règle suffit pour passer",
            "Pods app=postgres du namespace data 5432/TCP laisse passer api-egress",
            "Adresses 10.20.0.0/16 , sauf 10.20.9.0/24 443/TCP des adresses, pas des Pods",
            "Ce qui peut entrer dans postgres",
            "Tous les Pods des namespaces team=payments tous les ports laisse passer",
        ],
    );
    for word in ["marche", "fonctionne", "connecté"] {
        assert!(!text(center(&html)).contains(word), "{word}");
    }
}

#[test]
fn an_answer_the_app_cannot_be_sure_of_says_what_it_does_not_read() {
    let html = page("talk-unsure", &unsure(), &ui_of(&unsure()));
    in_order(
        &text(center(&html)),
        &[
            "laissent api joindre postgres, mais d'autres règles comptent aussi",
            "Réponse incomplète",
            "2 NetworkPolicy (crd.projectcalico.org) de data peuvent aussi décider",
            "Pas sûr NetworkPolicy (crd.projectcalico.org) peut aussi décider",
        ],
    );

    let mut report = blocked();
    report.gaps = vec![TalkGap {
        resource: "NetworkPolicy".to_string(),
        namespace: Some("shop".to_string()),
        read: ChainRead::Forbidden {
            verb: "list".to_string(),
            resource: "networkpolicies.networking.k8s.io".to_string(),
        },
    }];
    report.enforcer = Some(TalkEnforcer {
        name: "kube-flannel".to_string(),
        enforces: Sure::No,
    });
    let html = page("talk-gaps", &report, &talk_ui());
    in_order(
        &text(center(&html)),
        &[
            "Réponse incomplète",
            "list est refusé sur networkpolicies.networking.k8s.io dans shop",
            "kubectl auth can-i list networkpolicies.networking.k8s.io --namespace shop",
            "Ces règles ne sont peut-être pas appliquées",
            "kube-flannel n'applique pas les NetworkPolicies",
        ],
    );
}

/// "Lu à" is the moment of an answer: when nothing could be read, the page was only tried.
#[test]
fn a_page_that_read_nothing_says_when_it_was_tried() {
    for (nothing_read, word, other) in [(true, "Essayé à", "Lu à"), (false, "Lu à", "Essayé à")]
    {
        let mut own = blocked();
        own.nothing_read = nothing_read;
        let said = text(center(&page("talk-tried", &own, &talk_ui())));
        assert!(said.contains(word) && !said.contains(other), "{said}");
    }
}

#[test]
fn a_policy_of_cilium_that_refuses_wins_over_one_that_opens() {
    let html = page("talk-cilium", &refused(), &ui_of(&refused()));
    in_order(
        &text(center(&html)),
        &[
            "Les NetworkPolicies ne laissent pas storefront joindre api",
            "Il ne peut pas entrer refusé par quarantine",
            "Une seule règle suffit pour passer, sauf si une autre refuse",
            "Refuse : Ce que Cilium appelle cluster",
            "refuse quarantine",
            "Pods app=storefront du namespace shop , certaines requêtes seulement",
            "Les NetworkPolicies de Kubernetes et celles de Cilium sont comptées",
            "cilium tourne sur ce cluster",
        ],
    );
}

#[test]
fn around_a_workload_each_rule_says_the_pods_it_is_about_now() {
    let html = page("talk-around", &around(), &ui_of(&around()));
    in_order(
        &text(center(&html)),
        &[
            "Pod ou workload payments / api",
            "3 règles laissent entrer dans api, et 2 le laissent sortir",
            "Deployment, payments, 2 Pods",
            "Tout le reste est fermé, dans les deux sens",
            "Qui peut entrer api-ingress, allow-monitoring et default-deny",
            "8080/TCP aucun Pod n'a ces labels api-ingress",
            "ingress-nginx-controller , 2 Pods",
            "Tous les Pods du namespace monitoring 9090/TCP prometheus et 2 autres, 5 Pods",
            "Personne : cette policy n'a pas de règle",
            "Où il peut aller api-egress",
            "postgres , 1 Pod",
            "Adresses 10.20.0.0/16 , sauf 10.20.9.0/24 443/TCP hors du cluster",
            "Le DNS est fermé à api",
            "Toujours ouvert, quelles que soient les règles",
        ],
    );
    assert!(!center(&html).contains("tlk-way"));
}

#[test]
fn it_asks_for_what_to_pick_and_waits_without_a_false_answer() {
    let mut ui = UiState {
        talk: TalkUi::default(),
        ..talk_ui()
    };
    let html = page("talk-start", &blocked(), &ui);
    in_order(
        &text(center(&html)),
        &[
            "De à choisir",
            "Vers à choisir",
            "Choisissez deux Pods ou workloads",
        ],
    );
    assert!(!center(&html).contains("tlk-way") && !center(&html).contains("Lu à"));
    ui.talk.tab = TalkTab::Around;
    let html = page("talk-start-around", &blocked(), &ui);
    assert!(text(center(&html)).contains("Choisissez un Pod ou un workload"));

    // The question changed: the last answer is not about it.
    let mut ui = talk_ui();
    ui.talk.from = Some(kd_ui_dioxus::fixture::talk::end(
        kd_ui_dioxus::fixture::talk::postgres(),
    ));
    let html = page("talk-waiting", &blocked(), &ui);
    assert!(center(&html).contains("rgt-wait"));
    assert!(!text(center(&html)).contains("ne laissent pas"));
}

#[test]
fn a_popover_offers_the_workloads_and_the_ports() {
    let open = |field: Field, query: &str| {
        let mut ui = talk_ui();
        ui.talk.menu = Some(TalkMenu {
            field,
            query: query.to_string(),
            cursor: 0,
        });
        ui
    };
    let html = page("talk-pick", &blocked(), &open(Field::To, ""));
    in_order(
        &text(center(&html)),
        &[
            "data / postgres StatefulSet",
            "monitoring / node-exporter DaemonSet",
            "payments / api Deployment",
            "payments / debug Pod",
        ],
    );
    assert!(center(&html).contains("Chercher un Pod, ou écrire une adresse IP"));
    let html = page("talk-address", &blocked(), &open(Field::To, "10.20.0.7"));
    assert!(text(center(&html)).contains("10.20.0.7 adresse hors du cluster"));
    let html = page("talk-port", &blocked(), &open(Field::Port, ""));
    in_order(
        &text(center(&html)),
        &["tous les ports", "8080/TCP http", "9090/TCP metrics"],
    );
}

/// "View" is the word of a tab of the page, not of its buttons and its fields.
#[test]
fn a_button_or_a_field_says_its_name_then_its_key() {
    let html = page("talk-buttons", &blocked(), &talk_ui());
    for title in ["Échanger les deux (x)", "Port (p)", "Actualiser (r)"] {
        assert!(html.contains(&format!("title=\"{title}\"")), "{title}");
    }
    assert!(!center(&html).contains("Vue «"));
}

#[test]
fn it_holds_in_a_small_window_in_every_language_and_with_many_rules() {
    for locale in Locale::ALL {
        for (name, report) in [
            ("talk-blocked", blocked()),
            ("talk-allowed", allowed()),
            ("talk-unsure", unsure()),
            ("talk-cilium", refused()),
            ("talk-around", around()),
        ] {
            let ui = ui_of(&report);
            render_in(
                &format!("{name}-small-{locale}"),
                talk_fixture(report),
                ui,
                locale,
                SMALL,
            );
        }
    }
    let mut many = around();
    if let Some(TalkAnswer::Around(answer)) = many.answer.as_mut() {
        let rule = answer.into.rules[1].clone();
        answer.into.rules = (0..100)
            .map(|index| TalkRule {
                ports: vec![format!("{}/TCP", 8000 + index)],
                ..rule.clone()
            })
            .collect();
        answer.into.more_rules = 34;
    }
    let html = page("talk-many", &many, &ui_of(&many));
    in_order(
        &text(center(&html)),
        &[
            "134 règles laissent entrer dans api",
            "8099/TCP",
            "34 autres règles ne sont pas affichées",
        ],
    );
}

/// "Who may talk to it": the last line of "Related" of a Pod, a workload or a Service.
#[test]
fn the_detail_of_a_pod_and_of_a_workload_lead_to_the_page() {
    let draw = |name: &str, detail, ui| {
        let mut fixture = detail_fixture(detail);
        fixture.kinds = std::sync::Arc::new(kinds());
        render_in(name, fixture, ui, Locale::Fr, WINDOW)
    };
    let html = draw(
        "talk-link-pod",
        pod_detail(),
        detail_ui(detail_pod(), DetailTab::Overview),
    );
    in_order(
        &text(&html),
        &["Liés", "Node", "Réseau Qui peut lui parler"],
    );
    assert_eq!(html.matches("Qui peut lui parler").count(), 1);

    let mut detail = pod_detail();
    detail.key = api();
    detail.summary = DetailSummary::Other;
    let mut ui = detail_ui(api(), DetailTab::Overview);
    let kd_api::Kind::Resource(deployments) = api().kind else {
        panic!("a kind of its own");
    };
    ui.screen = Screen::Kind(deployments);
    let html = draw("talk-link-workload", detail.clone(), ui.clone());
    in_order(&text(&html), &["Liés", "Réseau Qui peut lui parler"]);
    assert!(html.contains("Qui peut entrer dans api, et où il peut aller"));

    // Nothing else is related to it: the section still says so.
    detail.metadata.owner = None;
    let html = draw("talk-link-alone", detail, ui);
    in_order(
        &text(&html),
        &[
            "Liés",
            "Aucun objet lié connu",
            "Réseau Qui peut lui parler",
        ],
    );
}

/// What a screen reader has of `html`: its text, with nothing put between two pieces.
fn read(html: &str) -> String {
    let pieces = html.split('<');
    let pieces = pieces.map(|piece| piece.split_once('>').map_or(piece, |(_, text)| text));
    let text = pieces.collect::<String>();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The title of a notice and its text are two pieces of one line.
#[test]
fn the_title_of_a_notice_ends_before_its_text() {
    let html = page("talk-read", &allowed(), &ui_of(&allowed()));
    let page = read(center(&html));
    let words = "à api Aucune règle ne le laisse joindre CoreDNS";
    assert!(page.contains(words), "{page}");
}
