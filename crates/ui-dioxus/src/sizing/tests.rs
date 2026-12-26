use kd_api::sizing::{SizingProgress, SizingUnread};

use super::*;
use crate::fixture::sizing::{
    SIZING_NOW, container, incomplete_report, key, opened, opened_ui, reading_report, report,
    sizing_ui, target, workload,
};
use crate::keys::{KeyContext, handle_key};
use crate::state::Region;

/// Plain spaces in place of the ones that do not break.
fn spaces(text: &str) -> String {
    text.replace(['\u{a0}', '\u{202f}'], " ")
}

fn french(report: &SizingReport, ui: &UiState) -> Page {
    page(
        &Catalog::french_utc(),
        report,
        &ui.sizing,
        &ui.namespace,
        SIZING_NOW,
    )
    .expect("a page")
}

fn lede(report: &SizingReport) -> String {
    spaces(&french(report, &sizing_ui()).lede.expect("a sentence"))
}

/// Presses `key` on the page, as the window does: its rows are there for the key.
fn press(ui: &mut UiState, report: &SizingReport, key: KeyInput) -> KeyOutcome {
    let pods = crate::fixture::screen_two_pods();
    let kinds = crate::fixture::access::kinds();
    ui.sizing.stops = page(
        &Catalog::french_utc(),
        report,
        &ui.sizing,
        &ui.namespace,
        SIZING_NOW,
    )
    .map(|page| stops(&page))
    .unwrap_or_default();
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
            namespace_token: true,
            kinds: &kinds,
        },
    );
    ui.sizing.stops = Vec::new();
    outcome
}

fn row<'a>(page: &'a Page, name: &str) -> &'a Row {
    page.lines
        .iter()
        .find_map(|line| match line {
            Line::Row(row) if row.name == name => Some(row.as_ref()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no row {name}"))
}

fn names(page: &Page) -> Vec<&str> {
    page.lines
        .iter()
        .filter_map(|line| match line {
            Line::Row(row) => Some(row.name.as_str()),
            _ => None,
        })
        .collect()
}

fn notes(page: &Page, name: &str) -> String {
    let panel = row(page, name).panel.as_ref().expect("unfolded");
    let notes: Vec<String> = panel
        .notes
        .iter()
        .map(|note| format!("{}{}", note.strong, note.text))
        .collect();
    spaces(&notes.join("\n"))
}

// ---------------------------------------------------------------- what is asked

fn asked(namespaces: &[&str], unfolded: Option<ObjectKey>) -> Asked {
    Asked {
        prometheus: target(),
        namespaces: namespaces.iter().map(ToString::to_string).collect(),
        unfolded,
    }
}

fn ask(namespaces: &[&str]) -> Command {
    Command::AskSizing {
        prometheus: target(),
        namespaces: namespaces.iter().map(ToString::to_string).collect(),
    }
}

#[test]
fn the_page_asks_only_on_screen_and_with_a_prometheus() {
    let mut ui = sizing_ui();
    assert_eq!(wanted(&ui), Some(asked(&[], None)));
    ui.namespace = NamespaceFilter::from_names(["shop".to_string()]);
    assert_eq!(wanted(&ui), Some(asked(&["shop"], None)));
    ui.prometheus = None;
    assert_eq!(wanted(&ui), None, "nothing is asked without a Prometheus");
    let mut elsewhere = sizing_ui();
    elsewhere.show_screen(Screen::Pods);
    assert_eq!(wanted(&elsewhere), None);
}

#[test]
fn only_what_changed_is_asked() {
    let cart = key(SizedKind::Deployment, "shop", "cart");
    let all = asked(&[], None);
    assert_eq!(subscription(None, 1, Some(&all)), [ask(&[])]);
    assert_eq!(subscription(Some(&(1, all.clone())), 1, Some(&all)), []);
    assert_eq!(
        subscription(Some(&(1, all.clone())), 1, Some(&asked(&["shop"], None))),
        [ask(&["shop"])]
    );
    let open = asked(&[], Some(cart.clone()));
    let unfold = |key: Option<&ObjectKey>| Command::UnfoldSizing { key: key.cloned() };
    assert_eq!(
        subscription(Some(&(1, all.clone())), 1, Some(&open)),
        [unfold(Some(&cart))]
    );
    assert_eq!(
        subscription(Some(&(1, open.clone())), 1, Some(&all)),
        [unfold(None)]
    );
    // Another context, or another Prometheus, starts from nothing.
    let whole = [ask(&[]), unfold(Some(&cart))];
    assert_eq!(
        subscription(Some(&(1, open.clone())), 2, Some(&open)),
        whole
    );
    let mut other = open.clone();
    other.prometheus.service = "thanos".to_string();
    assert_eq!(subscription(Some(&(1, other)), 1, Some(&open)), whole);
    // Leaving is said once.
    assert_eq!(
        subscription(Some(&(1, open)), 1, None),
        [Command::LeaveSizing]
    );
    assert_eq!(subscription(None, 1, None), []);
}

#[test]
fn the_report_of_another_prometheus_is_not_shown() {
    let report = report();
    assert!(shown(Some(&report), Some(&target())).is_some());
    let mut other = target();
    other.namespace = "observability".to_string();
    assert!(shown(Some(&report), Some(&other)).is_none());
    assert!(shown(Some(&report), None).is_none());
}

// ---------------------------------------------------------------- the sentence

#[test]
fn the_sentence_says_what_is_reserved_for_nothing_and_what_may_run_short() {
    let full = french(&report(), &sizing_ui());
    assert_eq!(
        spaces(full.lede.as_deref().expect("a sentence")),
        "36 cœurs et 54 Gi sont réservés pour rien, et 5 workloads risquent de manquer"
    );
    assert_eq!(
        spaces(full.facts.as_deref().expect("the share")),
        "C'est 19 % du CPU et 7 % de la mémoire que les Nodes offrent."
    );
    let only = |keep: &[&str]| {
        let mut report = report();
        report
            .workloads
            .retain(|workload| keep.contains(&workload.key.name.as_str()));
        report
    };
    assert_eq!(
        lede(&only(&["redis"])),
        "1 workload risque de manquer de CPU ou de mémoire"
    );
    assert_eq!(
        lede(&only(&["cart", "redis"])),
        "1 cœur et 1 Gi sont réservés pour rien, et 1 workload risque de manquer"
    );
    assert_eq!(
        lede(&only(&["ledger"])),
        "Ce que les workloads demandent suit ce qu'ils utilisent"
    );
    assert_eq!(
        lede(&only(&[])),
        "Aucun Deployment, StatefulSet ni DaemonSet ici"
    );
    assert_eq!(
        lede(&only(&["image-resizer"])),
        "1500m sont réservés pour rien",
        "one amount, with a verb that agrees"
    );
}

#[test]
fn without_the_nodes_the_share_is_not_said() {
    let mut report = report();
    report.offered_cpu = None;
    let facts = french(&report, &sizing_ui()).facts.expect("the memory");
    assert_eq!(
        spaces(&facts),
        "C'est 7 % de la mémoire que les Nodes offrent."
    );
    report.offered_memory = None;
    assert_eq!(french(&report, &sizing_ui()).facts, None);
}

#[test]
fn an_amount_is_written_as_people_write_it() {
    let french = Catalog::french_utc();
    let cpu = |value| spaces(&amount(&french, Resource::Cpu, value));
    let memory = |value| spaces(&amount(&french, Resource::Memory, value));
    assert_eq!(cpu(250), "250m");
    assert_eq!(cpu(1_000), "1 cœur");
    assert_eq!(cpu(1_500), "1,5 cœur");
    assert_eq!(cpu(1_250), "1,25 cœur");
    assert_eq!(cpu(2_000), "2 cœurs");
    assert_eq!(cpu(38_125), "38 cœurs");
    assert_eq!(memory(768), "768 Mi");
    assert_eq!(memory(1_024), "1 Gi");
    assert_eq!(memory(1_280), "1,25 Gi");
    assert_eq!(memory(3_350), "3,3 Gi");
    assert_eq!(memory(2_097_152), "2 Ti");
    let english = Catalog::french_utc().with_locale(kd_catalog::Locale::En);
    assert_eq!(
        spaces(&amount(&english, Resource::Memory, 1_280)),
        "1.25 Gi"
    );
    // The word agrees with the number that is written.
    assert_eq!(cpu(1_960), "2 cœurs");
    let cpu = |value| amount(&english, Resource::Cpu, value);
    assert_eq!(
        [1_000, 1_250, 1_500, 1_960].map(cpu),
        ["1 core", "1.25 cores", "1.5 cores", "2 cores"]
    );
}

// ---------------------------------------------------------------- the rows

#[test]
fn the_groups_come_in_the_order_of_what_to_do() {
    let page = french(&report(), &sizing_ui());
    let titles: Vec<String> = page
        .lines
        .iter()
        .filter_map(|line| match line {
            Line::Section(title, count, column, end) => {
                Some(format!("{title} {count} {column} {end}"))
            }
            Line::Fold(_, title, _, open) => Some(format!("{title} {open}")),
            _ => None,
        })
        .collect();
    assert_eq!(
        titles,
        [
            "À relever 5 Pourquoi false",
            "À baisser 11 En trop, tous ses Pods true",
            "Rien à changer, 7 false",
            "Pas assez de mesures, 2 false",
            "Suivis par un VerticalPodAutoscaler, 1 false",
        ]
    );
    assert_eq!(names(&page).len(), 16);
    assert_eq!(names(&page)[0], "checkout-api");
}

#[test]
fn a_tab_shows_its_group_only() {
    let mut ui = sizing_ui();
    set_tab(&mut ui, SizingTab::Raise);
    let page = french(&report(), &ui);
    assert_eq!(names(&page).len(), 5);
    assert!(!page.lines.iter().any(|line| matches!(line, Line::Fold(..))));
    ui.namespace = NamespaceFilter::from_names(["shop".to_string()]);
    let page = french(&report(), &ui);
    assert_eq!(
        page.lines,
        [Line::Text(
            "Aucun workload lu ne risque de manquer.".to_string()
        )]
    );
    assert_eq!(counts(&report(), &ui.namespace), [5, 0, 3]);
    assert_eq!(counts(&report(), &NamespaceFilter::default()), [26, 5, 11]);
}

#[test]
fn a_row_says_what_a_pod_uses_what_it_asks_for_and_why() {
    let page = french(&report(), &sizing_ui());
    let killed = row(&page, "checkout-api");
    assert_eq!(killed.cpu.tone, Tone::Plain);
    assert_eq!(killed.memory.tone, Tone::Hot);
    assert_eq!(spaces(&killed.memory.used), "745 Mi");
    assert_eq!(spaces(&killed.memory.asked), "512 Mi");
    let End::Why { text, title, tone } = &killed.end else {
        panic!("a reason");
    };
    assert_eq!(*tone, Tone::Hot);
    assert_eq!(spaces(text), "Tué faute de mémoire, 24/12 22:14");
    assert_eq!(
        spaces(title),
        "Tué faute de mémoire, 24/12 22:14, Pic au-dessus du demandé"
    );
    let (fill, tick) = killed.memory.bar.expect("a bar");
    assert!(
        fill > tick.expect("a tick"),
        "it uses more than it asks for"
    );

    let End::Why { text, .. } = &row(&page, "redis").end else {
        panic!("a reason");
    };
    assert_eq!(spaces(text), "Mémoire à 92 % de sa limite");

    let nothing = row(&page, "argocd-repo-server");
    assert_eq!(
        (nothing.cpu.asked.as_str(), nothing.memory.asked.as_str()),
        ("aucun", "aucune")
    );
    assert_eq!(nothing.cpu.bar, None, "nothing to compare with");
    let End::Why { text, tone, .. } = &nothing.end else {
        panic!("a reason");
    };
    assert_eq!((text.as_str(), *tone), ("Aucune request", Tone::Watch));

    assert_eq!(row(&page, "node-exporter").kind, "DaemonSet, un par Node");
    assert!(row(&page, "storefront").scaled);
    let End::Spare(cpu, memory) = &row(&page, "image-resizer").end else {
        panic!("what is spare");
    };
    assert_eq!(spaces(cpu.as_deref().expect("CPU")), "1,5 cœur");
    assert_eq!(*memory, None, "its memory is right");
}

#[test]
fn the_folded_groups_say_how_long_and_by_what() {
    let mut ui = sizing_ui();
    ui.sizing.groups = Group::ALL.into();
    let page = french(&report(), &ui);
    assert_eq!(
        row(&page, "gift-cards").end,
        End::Text("2 jours vus".to_string())
    );
    assert_eq!(
        row(&page, "canary").end,
        End::Text("jamais mesuré".to_string())
    );
    assert_eq!(row(&page, "canary").cpu.used, "–");
    assert_eq!(
        row(&page, "search-api").end,
        End::Text("search-api-vpa".to_string())
    );
    assert_eq!(row(&page, "ledger").end, End::Spare(None, None));
}

#[test]
fn a_long_group_is_cut_and_says_so() {
    let mut report = report();
    report.workloads = (0..230)
        .map(|index| {
            workload(
                SizedKind::Deployment,
                &format!("shop/app-{index:03}"),
                1,
                vec![container(
                    "app",
                    [10, 500, 0, 10, 0],
                    [100, 128, 0, 0, 0],
                    &[],
                )],
            )
        })
        .collect();
    let mut ui = sizing_ui();
    ui.sizing.tab = SizingTab::Lower;
    let shown = french(&report, &ui);
    assert_eq!(names(&shown).len(), MAX_ROWS);
    assert_eq!(
        shown.lines.last(),
        Some(&Line::Text(
            "30 de plus, non affichés\u{a0}: choisissez un namespace.".to_string()
        ))
    );
    // The unfolded one stays, wherever it is.
    ui.sizing.unfolded = Some(key(SizedKind::Deployment, "shop", "app-229"));
    let shown = french(&report, &ui);
    assert_eq!(names(&shown).len(), MAX_ROWS + 1);
    assert_eq!(names(&shown).last(), Some(&"app-229"));
}

// ---------------------------------------------------------------- what is missing

#[test]
fn nothing_is_said_before_the_first_answer() {
    let mut report = report();
    report.workloads.clear();
    report.read_at = None;
    report.reading = Some(SizingProgress { done: 0, total: 3 });
    let ui = sizing_ui();
    let catalog = Catalog::french_utc();
    let drawn =
        |report: &SizingReport| page(&catalog, report, &ui.sizing, &ui.namespace, SIZING_NOW);
    assert_eq!(drawn(&report), None);
    // The first group is there: the page shows it while the others are read.
    assert!(drawn(&reading_report()).is_some());
}

#[test]
fn a_slow_prometheus_a_refusal_and_the_rest_are_said() {
    let page = french(&incomplete_report(), &sizing_ui());
    assert_eq!(page.troubles.len(), 2);
    let slow = &page.troubles[0];
    assert!(
        spaces(&slow.text).contains("monitoring/prometheus-operated"),
        "{}",
        slow.text
    );
    assert_eq!(slow.again.as_deref(), Some("Réessayer"));
    assert_eq!(slow.command, None);
    let refused = &page.troubles[1];
    assert!(refused.text.contains("VerticalPodAutoscalers"));
    assert!(
        refused
            .text
            .ends_with("Une valeur proposée pourrait contrarier l'un d'eux.")
    );
    assert!(
        refused
            .command
            .as_deref()
            .is_some_and(|command| command.starts_with("kubectl auth can-i list"))
    );
    assert_eq!(refused.again, None);
    assert_eq!(page.unread, None, "one button reads on");

    let mut left = report();
    left.unread = vec![SizingUnread {
        namespace: "batch".to_string(),
        workloads: 42,
    }];
    let page = french(&left, &sizing_ui());
    let unread = page.unread.expect("what is left");
    assert_eq!(spaces(&unread.text), "42 workloads ne sont pas encore lus.");
    assert_eq!(unread.again.as_deref(), Some("Lire la suite"));
    // In a namespace that was read there is nothing left.
    let mut ui = sizing_ui();
    ui.namespace = NamespaceFilter::from_names(["shop".to_string()]);
    assert_eq!(french(&left, &ui).unread, None);
}

#[test]
fn every_refusal_of_the_prometheus_is_a_whole_sentence() {
    let locales = [
        kd_catalog::Locale::En,
        kd_catalog::Locale::Fr,
        kd_catalog::Locale::Es,
        kd_catalog::Locale::De,
        kd_catalog::Locale::Pt,
    ];
    for code in [
        Code::UsageHistoryForbidden,
        Code::UsageHistoryNotFound,
        Code::UsageHistoryUnreachable,
        Code::UsageHistoryTimeout,
        Code::UsageHistoryNotPrometheus,
        Code::UsageHistoryQueryFailed,
        Code::UsageHistoryTooLarge,
        Code::UsageHistoryRefused,
        Code::UsageHistorySeveralClusters,
    ] {
        for locale in locales {
            let mut report = report();
            report.workloads.clear();
            report.failed = Some(SizingFailure {
                code,
                params: [
                    (param::NAME.to_string(), target().to_string()),
                    (param::USER.to_string(), "alice".to_string()),
                    (param::COMMAND.to_string(), "kubectl auth can-i".to_string()),
                    (param::MESSAGE.to_string(), "too many samples".to_string()),
                ]
                .into(),
            });
            let ui = sizing_ui();
            let catalog = Catalog::french_utc().with_locale(locale);
            let page =
                page(&catalog, &report, &ui.sizing, &ui.namespace, SIZING_NOW).expect("a page");
            let text = &page.troubles[0].text;
            assert!(text.ends_with('.'), "{code:?} {locale:?}: {text}");
            assert!(!text.contains(".."), "{code:?} {locale:?}: {text}");
            assert!(!text.contains('{'), "{code:?} {locale:?}: {text}");
            assert!(!text.contains("usage_history"), "{code:?}: {text}");
            assert_eq!(
                page.troubles[0].command.is_some(),
                code == Code::UsageHistoryForbidden,
                "{code:?}"
            );
            assert!(page.lines.is_empty());
            assert!(page.lede.is_some());
        }
    }
}

// ---------------------------------------------------------------- the unfolded row

#[test]
fn an_unfolded_row_has_its_containers_its_notes_and_its_yaml() {
    let page = french(&opened("checkout-api"), &opened_ui("checkout-api"));
    let panel = row(&page, "checkout-api").panel.as_ref().expect("unfolded");
    let memory = &panel.containers[0].memory;
    assert_eq!(memory.proposed, Proposed::New("1\u{a0}Gi".to_string()));
    assert_eq!(memory.limit.as_deref(), Some("768\u{a0}Mi"));
    assert_eq!(memory.new_limit.as_deref(), Some("1,25\u{a0}Gi"));
    let Side::Yaml(lines) = &panel.side else {
        panic!("the YAML");
    };
    assert_eq!(lines[0], ("containers:".to_string(), false));
    assert!(lines.contains(&("        memory: 1Gi".to_string(), true)));
    let notes = notes(&page, "checkout-api");
    assert!(notes.contains(
        "Le vrai besoin de mémoire du conteneur api n'est pas connu : sa limite l'a coupé à 768 Mi."
    ));
    assert!(notes.contains("Mémoire : son pic, plus 20 %."));
    assert!(notes.contains("Argo CD gère ce Deployment"));
}

#[test]
fn the_notes_say_what_an_autoscaler_and_an_added_container_change() {
    let page = french(&opened("storefront"), &opened_ui("storefront"));
    assert!(notes(&page, "storefront").starts_with(
        "storefront vise 70 % de ce qui est demandé (CPU). Il ajoutera des Pods dès 280m, \
         contre 560m aujourd'hui. La valeur proposée en tient compte."
    ));
    let page = french(&opened("catalog-api"), &opened_ui("catalog-api"));
    assert!(notes(&page, "catalog-api").starts_with(
        "istio-proxy n'est pas dans ce Deployment : il est ajouté à la création des Pods."
    ));
    let panel = row(&page, "catalog-api").panel.as_ref().expect("unfolded");
    assert_eq!(
        panel
            .containers
            .iter()
            .map(|container| container.added)
            .collect::<Vec<_>>(),
        [false, true]
    );

    let mut report = opened("cart");
    for workload in &mut report.workloads {
        workload.loses_guaranteed = true;
    }
    let page = french(&report, &opened_ui("cart"));
    assert!(notes(&page, "cart").contains("Ces Pods quitteront la classe Guaranteed"));
}

#[test]
fn a_workload_without_a_proposal_says_why() {
    let mut ui = opened_ui("gift-cards");
    ui.sizing.groups = Group::ALL.into();
    let page = french(&opened("gift-cards"), &ui);
    let panel = row(&page, "gift-cards").panel.as_ref().expect("unfolded");
    assert_eq!(panel.side, Side::Nothing);
    assert_eq!(panel.containers[0].cpu.proposed, Proposed::None);
    assert_eq!(
        notes(&page, "gift-cards"),
        "2 jours vus seulement, sur 7 jours. Aucune valeur proposée : il faut 5 jours de \
         mesures sur 7."
    );

    let mut ui = opened_ui("search-api");
    ui.sizing.groups = Group::ALL.into();
    let page = french(&opened("search-api"), &ui);
    assert_eq!(
        notes(&page, "search-api"),
        "search-api-vpa choisit les requests de ce Deployment, ou les conseille : l'app n'en \
         propose aucune."
    );

    let mut ui = opened_ui("ledger");
    ui.sizing.groups = Group::ALL.into();
    let page = french(&opened("ledger"), &ui);
    let panel = row(&page, "ledger").panel.as_ref().expect("unfolded");
    assert_eq!(panel.containers[0].cpu.proposed, Proposed::Same);
    assert!(panel.notes.is_empty());
}

#[test]
fn the_side_says_why_there_is_no_yaml() {
    let side = |change: &dyn Fn(&mut SizingReport)| {
        let mut report = opened("cart");
        change(&mut report);
        let page = french(&report, &opened_ui("cart"));
        row(&page, "cart")
            .panel
            .as_ref()
            .expect("unfolded")
            .side
            .clone()
    };
    let text = |change: &dyn Fn(&mut SizingReport)| match side(change) {
        Side::Text(text) => text,
        side => panic!("{side:?}"),
    };
    assert!(matches!(side(&|_| {}), Side::Yaml(_)));
    assert_eq!(
        text(&|report| report.open = None),
        "Lecture de ce Deployment…"
    );
    let failed = |why: SizingUnreadable| {
        text(&move |report| {
            let open = report.open.as_mut().expect("open");
            open.yaml.clear();
            open.failed = Some(why);
        })
    };
    assert!(failed(SizingUnreadable::Forbidden).contains("(403)"));
    assert_eq!(
        failed(SizingUnreadable::Gone),
        "Ce Deployment n'existe plus."
    );
    assert!(failed(SizingUnreadable::Failed).contains("n'a pas pu être lu"));
    assert!(
        text(&|report| report.open.as_mut().expect("open").yaml.clear())
            .contains("n'a rien à éditer")
    );
    // The answer about another row is not shown under this one.
    assert_eq!(
        text(&|report| {
            report.open.as_mut().expect("open").key =
                key(SizedKind::Deployment, "shop", "catalog-api");
        }),
        "Lecture de ce Deployment…"
    );
}

#[test]
fn a_name_from_the_cluster_cannot_play_with_the_text() {
    let mut report = report();
    report.workloads.truncate(1);
    report.workloads[0].key.name = "api\u{202e}gpj".to_string();
    let page = french(&report, &sizing_ui());
    assert!(!names(&page)[0].contains('\u{202e}'));
}

// ---------------------------------------------------------------- the keys

#[test]
fn the_keys_walk_unfold_and_copy() {
    let report = report();
    let mut ui = sizing_ui();
    let selected = |ui: &UiState| ui.sizing.selected.clone().unwrap_or_default();
    let down = press(&mut ui, &report, KeyInput::char("j"));
    assert_eq!(selected(&ui), "StatefulSet/cache/redis");
    assert_eq!(
        down.effects,
        [Effect::RevealIssue("StatefulSet/cache/redis".to_string())]
    );
    press(&mut ui, &report, KeyInput::plain(KeyName::Enter));
    let redis = key(SizedKind::StatefulSet, "cache", "redis");
    assert_eq!(ui.sizing.unfolded, Some(redis));
    // Another row: the first one folds.
    press(&mut ui, &report, KeyInput::char("k"));
    press(&mut ui, &report, KeyInput::plain(KeyName::ArrowRight));
    let checkout = key(SizedKind::Deployment, "checkout", "checkout-api");
    assert_eq!(ui.sizing.unfolded, Some(checkout));
    press(&mut ui, &report, KeyInput::plain(KeyName::ArrowLeft));
    assert_eq!(ui.sizing.unfolded, None);
    // The last line is a folded group.
    press(&mut ui, &report, KeyInput::plain(KeyName::End));
    assert_eq!(selected(&ui), group_id(Group::Autoscaled));
    press(&mut ui, &report, KeyInput::plain(KeyName::Enter));
    assert!(ui.sizing.groups.contains(&Group::Autoscaled));
    press(&mut ui, &report, KeyInput::plain(KeyName::Home));
    assert_eq!(selected(&ui), "Deployment/checkout/checkout-api");

    assert_eq!(
        press(&mut ui, &report, KeyInput::char("c")).effects,
        [Effect::CopySizing]
    );
    let again = press(&mut ui, &report, KeyInput::char("r"));
    assert!(matches!(
        again.effects.as_slice(),
        [Effect::Send {
            command: Command::RefreshSizing,
            ..
        }]
    ));
    assert!(press(&mut ui, &report, KeyInput::char("3")).handled);
    assert_eq!(ui.sizing.tab, SizingTab::Lower);
    assert_eq!(ui.sizing.selected, None);
    assert_eq!(ui.focus, Region::Table);
}

#[test]
fn without_a_prometheus_enter_opens_its_setting() {
    let mut ui = sizing_ui();
    ui.prometheus = None;
    for ignored in ["r", "c", "2", "j"] {
        let outcome = press(&mut ui, &report(), KeyInput::char(ignored));
        assert_eq!(outcome.effects, [], "{ignored}");
        assert_eq!(ui.sizing, SizingUi::default(), "{ignored}");
    }
    assert!(press(&mut ui, &report(), KeyInput::plain(KeyName::Enter)).handled);
    assert!(ui.prometheus_setting.is_some(), "the setting is open");
}

#[test]
fn edit_opens_the_object_with_the_values_in_hand() {
    let mut ui = opened_ui("cart");
    let report = opened("cart");
    let cart = report
        .workloads
        .iter()
        .find(|workload| workload.key.name == "cart")
        .expect("cart");
    let kinds = crate::fixture::access::kinds();
    edit(&mut ui, cart, &kinds);
    let detail = ui.detail.as_ref().expect("a detail");
    assert_eq!(detail.key, cart.key);
    assert_eq!(detail.tab, kd_api::detail::DetailTab::Yaml);
    let editing = detail.edit.as_ref().expect("an editor");
    assert!(editing.proposal.is_some());
}
