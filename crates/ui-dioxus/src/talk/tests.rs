use kd_api::talk::TalkBetween;

use super::*;
use crate::fixture::talk::{
    allowed, answer, api, api_service, around, between, blocked, end, open_half, policy, postgres,
    refused, report, rule, ruled_half, side, storefront, talk_ui, tcp, ui_of, unsure,
};
use crate::keys::{go_back, handle_key};
use crate::talk::words::{FateTone, Mark};
use kd_api::resources::cert_manager::ChainRead;
use kd_api::talk::{
    CheckWhat, HalfWhy, SideState, Sure, TalkGap, TalkPass, TalkPeer, TalkRule, TalkWay,
};

/// Presses `key` on the page, as the window does: its rows are there for the key.
fn press(ui: &mut UiState, report: &TalkReport, key: KeyInput) -> KeyOutcome {
    let pods = crate::fixture::screen_two_pods();
    let kinds = crate::fixture::access::kinds();
    let shown =
        shown(Some(report), &ui.talk).and_then(|report| page(&catalog(), report, &ui.talk, None));
    ui.talk.stops = shown.map(|page| stops(&page)).unwrap_or_default();
    let outcome = handle_key(
        ui,
        &key,
        &KeyContext {
            table: &pods,
            picker: &[],
            picker_files: &[],
            chain_focus: &[],
            chain_objects: &[],
            chain_shown: false,
            chain_steps: &[],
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
            kinds: &kinds,
        },
    );
    ui.talk.stops = Vec::new();
    outcome
}

fn catalog() -> Catalog {
    Catalog::french_utc()
}

fn named(name: KeyName) -> KeyInput {
    KeyInput {
        key: name,
        ..KeyInput::char("")
    }
}

/// The page of `report` in French, on its own question.
fn french(report: &TalkReport) -> Page {
    page(&catalog(), report, &ui_of(report).talk, Some("kind-dev")).expect("an answer")
}

fn plain(text: &str) -> String {
    text.replace(['\u{a0}', '\u{202f}'], " ")
}

fn facts(page: &Page) -> Vec<String> {
    page.facts
        .iter()
        .map(|fact| plain(&crate::access::joined(fact)))
        .collect()
}

fn rules(page: &Page) -> Vec<&words::Rule> {
    page.lines
        .iter()
        .filter_map(|line| match line {
            Line::Rule(rule) => Some(rule.as_ref()),
            _ => None,
        })
        .collect()
}

/// The answer of `report`, changed by `change`.
fn with(report: TalkReport, change: impl FnOnce(&mut TalkBetween)) -> TalkReport {
    let mut report = report;
    if let Some(TalkAnswer::Between(answer)) = report.answer.as_mut() {
        change(answer);
    }
    report
}

// ---------------------------------------------------------------- the question

#[test]
fn the_page_asks_while_it_is_open_and_says_when_it_is_left() {
    let mut ui = talk_ui();
    let wanted = query(&ui).expect("a question");
    assert_eq!(wanted, between(storefront(), api()));
    let (command, sent) = subscription(None, 1, Some(wanted.clone())).expect("a first question");
    assert_eq!(
        command,
        Command::AskTalk {
            query: wanted.clone()
        }
    );
    assert_eq!(subscription(sent.as_ref(), 1, Some(wanted.clone())), None);
    // Another context: the same question is asked again.
    assert!(subscription(sent.as_ref(), 2, Some(wanted)).is_some());
    // Another port is another question.
    ui.talk.port = Some(tcp(8080));
    assert!(subscription(sent.as_ref(), 1, query(&ui)).is_some());
    ui.show_screen(Screen::Pods);
    assert_eq!(query(&ui), None);
    assert_eq!(
        subscription(sent.as_ref(), 1, None),
        Some((Command::LeaveTalk, None))
    );
    assert_eq!(subscription(None, 1, None), None);
}

#[test]
fn an_answer_to_another_question_is_not_shown() {
    let mut ui = talk_ui().talk;
    let report = blocked();
    assert!(shown(Some(&report), &ui).is_some());
    ui.port = Some(tcp(8080));
    assert!(shown(Some(&report), &ui).is_none());
    let empty = TalkReport {
        answer: None,
        ..blocked()
    };
    assert!(shown(Some(&empty), &talk_ui().talk).is_none());
}

#[test]
fn only_what_has_pods_behind_it_can_be_an_end() {
    assert!(is_end(&api()));
    assert!(is_end(&postgres()));
    assert!(is_end(&api_service()));
    assert!(is_end(&ObjectKey::namespaced(
        Kind::Pod,
        "payments",
        "debug"
    )));
    assert!(!is_end(&ObjectKey::namespaced(
        Kind::Secret,
        "payments",
        "db"
    )));
    assert!(!is_end(&policy("payments", "api-ingress")));
    assert!(!is_end(&ObjectKey::cluster(
        Kind::Resource(ResourceId::of("", "nodes")),
        "node-1"
    )));
}

// ---------------------------------------------------------------- the words

#[test]
fn the_sentence_says_what_the_rules_let_through_and_never_that_it_works() {
    assert_eq!(
        french(&blocked()).lede,
        "Les NetworkPolicies ne laissent pas storefront joindre api"
    );
    assert_eq!(
        plain(&french(&allowed()).lede),
        "Les NetworkPolicies laissent api joindre postgres, sur le port 5432/TCP seulement"
    );
    assert_eq!(
        plain(&french(&unsure()).lede),
        "Les NetworkPolicies laissent api joindre postgres, mais d'autres règles comptent aussi"
    );
    assert_eq!(
        plain(&french(&around()).lede),
        "3 règles laissent entrer dans api, et 2 le laissent sortir"
    );
    let on_port = TalkReport {
        query: TalkQuery::Between {
            from: Some(end(storefront())),
            to: Some(end(api())),
            port: Some(tcp(80)),
        },
        ..with(blocked(), |answer| answer.pod_port = Some(tcp(8080)))
    };
    let page = french(&on_port);
    assert_eq!(
        plain(&page.lede),
        "Les NetworkPolicies ne laissent pas storefront joindre api sur 80/TCP"
    );
    assert!(
        facts(&page).contains(
            &"Le port 80/TCP du Service mène au port 8080/TCP de ses Pods : les policies ne \
          connaissent que le second"
                .to_string()
        )
    );
}

#[test]
fn an_end_without_pods_says_it_and_shows_no_rule() {
    for (state, says) in [
        (SideState::Gone, "api n'existe plus"),
        (SideState::Ended, "api est terminé : il n'a plus de réseau"),
        (SideState::NoPods, "Aucun Pod derrière api"),
    ] {
        let report = with(blocked(), |answer| {
            answer.to.state = state;
            answer.to.pods = 0;
            answer.passes = TalkPass::Unknown;
            answer.out.passes = TalkPass::Unknown;
            answer.into.passes = TalkPass::Unknown;
        });
        let page = french(&report);
        assert_eq!(plain(&page.lede), says);
        assert!(page.facts.is_empty());
        assert!(page.lines.is_empty());
        let way = page.way.expect("the way");
        assert_eq!(way.to.about, "Deployment, payments");
        assert_eq!(way.into.mark, Mark::Unsure);
    }
}

#[test]
fn the_nearest_rule_says_the_one_thing_that_misses() {
    let near = |what: CheckWhat, wanted: &str, found: Option<&str>| {
        let check = crate::fixture::talk::check(what, wanted, found, Sure::No);
        let near = TalkRule {
            near: true,
            checks: vec![check],
            ..rule(
                policy("payments", "api-ingress"),
                TalkPeer::Everybody,
                &["8080/TCP"],
            )
        };
        let page = french(&with(blocked(), |answer| {
            answer.into = ruled_half(TalkWay::In, TalkPass::Nothing, vec![near]);
        }));
        let fate = crate::access::joined(&rules(&page)[0].fate.parts);
        assert_eq!(rules(&page)[0].fate.tone, FateTone::Missing);
        (facts(&page).concat(), plain(&fate))
    };
    assert_eq!(
        near(CheckWhat::Label, "tier=front", Some("tier=web")),
        (
            "Une règle le vise presque : elle demande le label tier=front, storefront a tier=web"
                .to_string(),
            "tier=web au lieu de front".to_string()
        )
    );
    assert_eq!(
        near(CheckWhat::Label, "tier=front", None).1,
        "sans tier=front"
    );
    assert_eq!(
        near(CheckWhat::Namespace, "web", Some("shop")),
        (
            "Une règle le vise presque : elle demande le namespace web, storefront est dans shop"
                .to_string(),
            "shop au lieu de web".to_string()
        )
    );
    assert_eq!(
        near(CheckWhat::Port, "9090/TCP", Some("http 8080/TCP")).0,
        "Une règle le vise presque : elle ouvre 9090/TCP, pas http 8080/TCP"
    );
}

/// The column has the address in its title: the line says what it is.
#[test]
fn an_address_under_a_rule_for_pods_is_said_to_be_one() {
    let is_pod = crate::fixture::talk::check(CheckWhat::Pods, "", Some("203.0.113.9"), Sure::No);
    let page = french(&with(blocked(), |answer| {
        let asked = TalkRule {
            near: true,
            checks: vec![is_pod],
            ..rule(policy("payments", "api-ingress"), TalkPeer::Everybody, &[])
        };
        answer.into = ruled_half(TalkWay::In, TalkPass::Nothing, vec![asked]);
    }));
    let shown = page.lines.iter().find_map(|line| match line {
        Line::Checks(checks) => checks.rows.first(),
        _ => None,
    });
    let line = shown.expect("what the rule asks for");
    assert_eq!(
        (line.what.as_str(), line.wanted.as_str()),
        ("Ce que c'est", "un Pod")
    );
    assert_eq!(line.found, "adresse hors du cluster");
    assert!(line.is_said, "words, not a value");
}

#[test]
fn a_rule_that_refuses_says_so_and_so_does_one_that_keeps_some_requests() {
    let page = french(&refused());
    let shown = rules(&page);
    let who = |rule: &words::Rule| plain(&crate::access::joined(&rule.who));
    assert_eq!(who(shown[0]), "Refuse : Ce que Cilium appelle cluster");
    assert_eq!(shown[0].fate.tone, FateTone::Missing);
    assert_eq!(
        who(shown[1]),
        "Pods app=storefront du namespace shop, certaines requêtes seulement"
    );
    let way = page.way.as_ref().expect("the way");
    assert_eq!(way.into.mark, Mark::Shut);
    assert_eq!(way.into.text, "refusé par quarantine");
    assert!(matches!(
        &page.lines[0],
        Line::Section(title, note)
            if title == "Ce qui peut entrer dans api"
                && note == "Une seule règle suffit pour passer, sauf si une autre refuse"
    ));
    assert!(plain(&page.limits[1]).contains("celles de Cilium"));
}

#[test]
fn what_the_app_cannot_know_is_said() {
    // Policies of another kind.
    let page = french(&unsure());
    let gaps: Vec<String> = page.gaps.iter().map(|gap| plain(&gap.text)).collect();
    assert_eq!(
        gaps,
        [
            "2 NetworkPolicy (crd.projectcalico.org) de data peuvent aussi décider. \
             L'app ne lit pas ces règles.",
            "1 GlobalNetworkPolicy (crd.projectcalico.org) du cluster entier peut aussi \
             décider. L'app ne lit pas ces règles.",
        ]
    );
    let way = page.way.expect("the way");
    assert_eq!((way.out.mark, way.into.mark), (Mark::Open, Mark::Unsure));
    // A right that misses, with the command that checks it.
    let unread = ChainRead::Forbidden {
        verb: "list".to_string(),
        resource: "networkpolicies.networking.k8s.io".to_string(),
    };
    let mut report = with(blocked(), |answer| {
        answer.passes = TalkPass::Unknown;
        answer.into = kd_api::talk::TalkHalf {
            passes: TalkPass::Unknown,
            why: HalfWhy::Unread {
                read: unread.clone(),
            },
            ..open_half(TalkWay::In)
        };
    });
    report.gaps = vec![TalkGap {
        resource: "NetworkPolicy".to_string(),
        namespace: Some("payments".to_string()),
        read: unread,
    }];
    let page = french(&report);
    assert!(page.lede.starts_with("L'app ne peut pas dire si"));
    assert_eq!(page.gaps.len(), 1);
    assert!(page.gaps[0].text.contains("dans payments"));
    assert_eq!(
        page.gaps[0].command.as_deref(),
        Some(
            "kubectl auth can-i list networkpolicies.networking.k8s.io --namespace payments \
             --context=kind-dev"
        )
    );
    // A network plugin that applies nothing.
    let mut report = blocked();
    report.enforcer = Some(kd_api::talk::TalkEnforcer {
        name: "kube-flannel".to_string(),
        enforces: Sure::No,
    });
    let page = french(&report);
    assert_eq!(page.notices.len(), 1);
    assert!(page.notices[0].text.starts_with("kube-flannel"));
    assert_eq!(page.limits.len(), 2);
    report.enforcer = None;
    assert!(french(&report).limits[2].contains("aucun plugin réseau"));
}

#[test]
fn two_ends_of_one_name_are_told_apart() {
    let twin = ObjectKey {
        namespace: Some("staging".to_string()),
        ..api()
    };
    let answer = answer(
        side(twin.clone(), 1, &[]),
        side(api(), 2, &[]),
        open_half(TalkWay::Out),
        open_half(TalkWay::In),
    );
    let report = report(between(twin, api()), TalkAnswer::Between(Box::new(answer)));
    assert_eq!(
        french(&report).lede,
        "Les NetworkPolicies laissent staging/api joindre payments/api"
    );
}

// ---------------------------------------------------------------- the popovers

/// The labels of the popover of `field` with `query`.
fn offered(ui: &TalkUi, field: Field, query: &str) -> Vec<String> {
    let menu = TalkMenu {
        field,
        query: query.to_string(),
        cursor: 0,
    };
    choices(&catalog(), &menu, ui, Some(&blocked()))
        .into_iter()
        .map(|choice| choice.label)
        .collect()
}

#[test]
fn an_end_is_a_workload_a_pod_or_an_address_that_is_typed() {
    let ui = talk_ui().talk;
    assert_eq!(offered(&ui, Field::From, "").len(), 5);
    assert_eq!(
        offered(&ui, Field::From, "pay"),
        ["payments / api", "payments / debug"]
    );
    assert_eq!(offered(&ui, Field::To, "data/post"), ["data / postgres"]);
    assert_eq!(offered(&ui, Field::To, "10.20.0.7"), ["10.20.0.7"]);
    assert_eq!(offered(&ui, Field::To, "fd00::1"), ["fd00::1"]);
    // An address has no policy to show around it.
    assert!(offered(&ui, Field::Who, "10.20.0.7").is_empty());
    // A Service came from a link: it is still offered, first and checked.
    let ui = TalkUi {
        who: Some(end(api_service())),
        ..TalkUi::default()
    };
    let menu = TalkMenu {
        field: Field::Who,
        query: String::new(),
        cursor: 0,
    };
    let rows = choices(&catalog(), &menu, &ui, Some(&blocked()));
    assert_eq!(rows.len(), 6);
    assert_eq!(rows[0].hint.as_deref(), Some("Service"));
    assert!(rows[0].checked);
}

#[test]
fn a_port_is_one_of_the_second_end_or_one_that_is_typed() {
    let mut ui = talk_ui().talk;
    assert_eq!(
        offered(&ui, Field::Port, ""),
        ["tous les ports", "8080/TCP", "9090/TCP"]
    );
    assert_eq!(offered(&ui, Field::Port, "metr"), ["9090/TCP"]);
    assert_eq!(offered(&ui, Field::Port, "53/udp"), ["53/UDP"]);
    assert_eq!(offered(&ui, Field::Port, "8080"), ["8080/TCP"]);
    assert!(offered(&ui, Field::Port, "nope").is_empty());
    ui.port = Some(tcp(443));
    assert_eq!(offered(&ui, Field::Port, "").len(), 4);
    // The ports of another end are not those of this one.
    ui.to = Some(end(postgres()));
    ui.port = None;
    assert_eq!(offered(&ui, Field::Port, ""), ["tous les ports"]);
}

#[test]
fn another_second_end_leaves_the_port() {
    let mut ui = talk_ui();
    ui.talk.port = Some(tcp(8080));
    ui.talk.toggled = ["in-x".to_string()].into();
    open_menu(&mut ui, Field::From);
    pick(&mut ui, Pick::End(end(postgres())));
    assert_eq!(ui.talk.port, Some(tcp(8080)));
    assert!(ui.talk.menu.is_none() && ui.talk.toggled.is_empty());
    open_menu(&mut ui, Field::To);
    pick(&mut ui, Pick::End(end(storefront())));
    assert_eq!(ui.talk.port, None);
    ui.talk.port = Some(tcp(3000));
    swap(&mut ui);
    assert_eq!(ui.talk.from, Some(end(storefront())));
    assert_eq!(ui.talk.to, Some(end(postgres())));
    assert_eq!(ui.talk.port, None);
}

// ---------------------------------------------------------------- the keys

#[test]
fn the_keys_do_what_the_module_says() {
    let report = blocked();
    let mut ui = talk_ui();
    let first = "in-kubernetes-payments/api-ingress-0";
    // The nearest rule shows what it asks for at once.
    let open = |ui: &UiState| {
        page(&catalog(), &report, &ui.talk, None)
            .expect("an answer")
            .lines
            .iter()
            .filter(|line| matches!(line, Line::Checks(_)))
            .count()
    };
    assert_eq!(open(&ui), 1);
    press(&mut ui, &report, named(KeyName::ArrowLeft));
    assert_eq!(open(&ui), 0);
    press(&mut ui, &report, named(KeyName::ArrowRight));
    assert_eq!(open(&ui), 1);
    assert_eq!(ui.talk.selected.as_deref(), Some(first));
    let outcome = press(&mut ui, &report, KeyInput::char("j"));
    let second = "in-kubernetes-payments/api-ingress-1".to_string();
    assert_eq!(outcome.effects, vec![Effect::RevealIssue(second.clone())]);
    press(&mut ui, &report, named(KeyName::ArrowRight));
    assert_eq!(open(&ui), 2);
    press(&mut ui, &report, named(KeyName::End));
    press(&mut ui, &report, KeyInput::char("j"));
    assert_eq!(
        ui.talk.selected.as_deref(),
        Some("in-kubernetes-payments/default-deny-0")
    );
    // Nothing to unfold on a policy without a rule.
    press(&mut ui, &report, named(KeyName::ArrowRight));
    assert_eq!(open(&ui), 2);

    press(&mut ui, &report, KeyInput::char("p"));
    assert_eq!(
        ui.talk.menu.as_ref().map(|menu| menu.field),
        Some(Field::Port)
    );
    close_menu(&mut ui);
    press(&mut ui, &report, KeyInput::char("/"));
    assert_eq!(
        ui.talk.menu.as_ref().map(|menu| menu.field),
        Some(Field::To)
    );
    close_menu(&mut ui);
    let outcome = press(&mut ui, &report, KeyInput::char("r"));
    assert_eq!(outcome.effects, refresh());
    press(&mut ui, &report, KeyInput::char("x"));
    assert_eq!(ui.talk.from, Some(end(api())));
    press(&mut ui, &report, KeyInput::char("2"));
    assert_eq!(ui.talk.tab, TalkTab::Around);
    assert_eq!(
        ui.talk.who,
        Some(end(storefront())),
        "the end talked to is the one of the other tab"
    );
    // No port and no second end there.
    press(&mut ui, &report, KeyInput::char("p"));
    assert!(ui.talk.menu.is_none());
}

#[test]
fn enter_opens_the_policy_and_the_way_back_has_its_question() {
    let report = blocked();
    let mut ui = talk_ui();
    ui.talk.port = None;
    press(&mut ui, &report, named(KeyName::Enter));
    let detail = ui.detail.as_ref().expect("the detail of the policy");
    assert_eq!(detail.key, policy("payments", "api-ingress"));
    let policies = ResourceId::of("networking.k8s.io", "networkpolicies");
    assert_eq!(
        ui.screen,
        Screen::Kind(policies),
        "over the list of its kind"
    );
    ui.talk = TalkUi::default();
    let _ = go_back(&mut ui);
    assert_eq!(ui.screen, Screen::Talk);
    assert!(ui.detail.is_none());
    assert_eq!(query(&ui), Some(between(storefront(), api())));
}

#[test]
fn a_link_asks_around_its_object_and_comes_back() {
    let mut ui = UiState::default();
    ui.show_screen(Screen::Pods);
    let _ = crate::keys::chain_click(&mut ui, |ui| open_around(ui, api_service()));
    assert_eq!(ui.screen, Screen::Talk);
    assert_eq!(
        query(&ui),
        Some(TalkQuery::Around {
            who: Some(end(api_service()))
        })
    );
    // The other tab asks who reaches it.
    set_tab(&mut ui, TalkTab::Between);
    assert_eq!(ui.talk.to, Some(end(api_service())));
    assert_eq!(ui.talk.from, None);
    let _ = go_back(&mut ui);
    assert_eq!(ui.screen, Screen::Pods);
}

#[test]
fn another_context_leaves_the_question() {
    let mut ui = talk_ui();
    ui.reset_for_new_context();
    assert_eq!(ui.talk, TalkUi::default());
}
