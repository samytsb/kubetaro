//! What the page and the tab say and do (X1 to X10 of `docs/behaviour.md`).

use std::collections::BTreeSet;

use kd_api::resources::ResourceId;
use kd_api::scans::{ContainerFinding, ScansLost, WorkloadScans, flaw_link};
use kd_api::view::NamespaceFilter;
use kd_api::{Kind, ObjectKey};
use kd_catalog::Catalog;

use super::*;
use crate::fixture::scans::{
    BOTH, CHECKOUT, IMAGES_ONLY, POLICIES_ONLY, SCANS_NOW, counts, key, reading_report, refused,
    report, scan_kinds, scans_ui, stops as rows, tab_ui, workload_scans,
};
use crate::keys::handle_key;
use crate::state::Region;

fn catalog() -> Catalog {
    Catalog::french_utc()
}

/// The page of `report` for `ui`, with plain spaces.
fn shown(report: &ScansReport, ui: &ScansUi) -> Page {
    page(&catalog(), report, ui, SCANS_NOW)
        .and_then(Shown::page)
        .expect("a page")
}

fn plain_spaces(text: &str) -> String {
    text.replace(['\u{a0}', '\u{202f}'], " ")
}

fn names(page: &Page) -> Vec<String> {
    page.lines
        .iter()
        .filter_map(|line| match line {
            Line::Image(row) => Some(row.name.clone()),
            Line::Rule(row) => Some(row.name.clone()),
            _ => None,
        })
        .collect()
}

fn folds(page: &Page) -> Vec<(Group, usize)> {
    page.lines
        .iter()
        .filter_map(|line| match line {
            Line::Fold(fold) => Some((fold.group, fold.count)),
            _ => None,
        })
        .collect()
}

fn image<'a>(page: &'a Page, name: &str) -> &'a ImageRow {
    page.lines
        .iter()
        .find_map(|line| match line {
            Line::Image(row) if row.name == name => Some(&**row),
            _ => None,
        })
        .expect("the image")
}

#[test]
fn what_has_a_fix_comes_first_and_the_rest_is_folded_with_its_number() {
    let page = shown(&report(), &ScansUi::default());
    assert_eq!(
        names(&page),
        [
            "checkout-api",
            "keycloak",
            "postgres",
            "catalog",
            "controller",
            "grafana",
            "redis",
            "mailer"
        ]
    );
    assert_eq!(
        folds(&page),
        [
            (Group::Unread, 2),
            (Group::NoFix, 2),
            (Group::Minor, 2),
            (Group::Empty, 1),
            (Group::Unscanned, 2)
        ]
    );
    assert_eq!(
        plain_spaces(&page.lede),
        "Un correctif existe pour 15 vulnérabilités critiques et 115 hautes, dans 8 images"
    );
    let postgres = image(&page, "postgres");
    assert!(postgres.old, "9 days");
    assert_eq!(postgres.runs, "orders-db");
    assert_eq!(
        postgres.runs_more.as_deref().map(plain_spaces),
        Some("et 3 autres".to_string())
    );
}

/// Whatever the filters, an image nobody scanned is there: leaving it out would say that it has
/// nothing.
#[test]
fn an_image_without_a_report_shows_whatever_the_filters() {
    for floor in Floor::ALL {
        for fixable in [false, true] {
            let ui = ScansUi {
                floor,
                fixable,
                ..ScansUi::default()
            };
            let folds = folds(&shown(&report(), &ui));
            assert!(folds.contains(&(Group::Unscanned, 2)), "{floor:?}");
            let keeps_unread = folds.iter().any(|(group, _)| *group == Group::Unread);
            assert!(keeps_unread, "{floor:?}: nobody knows whether it has a fix");
        }
    }
    let critical = ScansUi {
        floor: Floor::Critical,
        fixable: true,
        ..ScansUi::default()
    };
    assert_eq!(
        folds(&shown(&report(), &critical)),
        [(Group::Unread, 1), (Group::Unscanned, 2)]
    );
}

/// Each reason why nothing is known has its own words, and none of them is good news.
#[test]
fn no_report_is_never_said_to_be_nothing() {
    let mut ui = ScansUi {
        groups: BTreeSet::from([Group::Unscanned, Group::Empty]),
        ..ScansUi::default()
    };
    let page = shown(&report(), &ui);
    let cell = |name: &str| match &image(&page, name).fix {
        FixCell::Text(text) => plain_spaces(text),
        FixCell::Of(..) => panic!("{name} has a number"),
    };
    let words = catalog();
    assert_eq!(
        cell("debug-tools"),
        plain_spaces(&words.text(keys::CELL_NONE))
    );
    assert_eq!(cell("front"), plain_spaces(&words.text(keys::CELL_CHANGED)));
    assert_eq!(image(&page, "debug-tools").critical.text, "–", "not a zero");
    assert_eq!(image(&page, "static").critical.text, "0");
    for (name, strong) in [
        ("ghcr.io/shop/debug-tools:latest", keys::NO_REPORT),
        ("ghcr.io/shop/front:3.3.0", keys::CHANGED),
    ] {
        ui.unfolded = Some(Unfolded::Image(name.to_string()));
        let page = shown(&report(), &ui);
        let panel = page.lines.iter().find_map(|line| match line {
            Line::Image(row) => row.panel.as_ref(),
            _ => None,
        });
        assert_eq!(panel.expect("unfolded").notes[0].strong, words.text(strong));
    }
    // Nothing scanned at all, and a list that was refused: two other sentences.
    let mut none = report();
    for image in &mut none.images {
        image.counts = None;
        image.fixes = None;
    }
    let page = shown(&none, &ScansUi::default());
    assert_eq!(page.lede, words.text(keys::LEDE_NO_REPORT));
    none.gaps = vec![refused()];
    for image in &mut none.images {
        image.doubt = None;
    }
    let page = shown(&none, &ScansUi::default());
    assert_eq!(page.lede, words.text(keys::LEDE_UNREADABLE));
    assert_eq!(folds(&page), [(Group::Refused, 17)], "not \"no report\"");
    assert_eq!(tab_count(&none, ScansTab::Images), Some(17), "what runs");
    assert!(page.gaps[0].command.as_deref().is_some_and(|command| {
        command.starts_with("kubectl auth can-i list vulnerabilityreports")
    }));
}

/// A refusal in one namespace says nothing of the images of the others, and a zero is not shown
/// for what was not read.
#[test]
fn a_refused_list_is_not_a_missing_report() {
    let words = catalog();
    let mut own = report();
    own.gaps = vec![ScanGap {
        namespace: Some("web".to_string()),
        ..refused()
    }];
    for image in &mut own.images {
        if image.image.contains("front") {
            image.doubt = None;
        }
    }
    let on = Unfolded::Image("ghcr.io/shop/front:3.3.0".to_string());
    let ui = ScansUi {
        groups: BTreeSet::from([Group::Unscanned, Group::Refused]),
        unfolded: Some(on),
        ..ScansUi::default()
    };
    let page = shown(&own, &ui);
    let found = folds(&page);
    assert!(found.contains(&(Group::Unscanned, 1)), "{found:?}");
    assert!(found.contains(&(Group::Refused, 1)), "{found:?}");
    let front = image(&page, "front");
    assert_eq!(front.fix, FixCell::Text(words.text(keys::CELL_UNREAD)));
    let panel = front.panel.as_ref().expect("unfolded");
    assert_eq!(panel.notes[0].strong, words.text(keys::REFUSED));

    own.images.clear();
    own.images_total = 0;
    assert_eq!(tab_count(&own, ScansTab::Images), None);
    assert_eq!(tab_count(&own, ScansTab::Rules), Some(6));
    own.gaps.clear();
    assert_eq!(tab_count(&own, ScansTab::Images), Some(0), "nothing runs");
    assert_eq!(tab_count(&reading_report(), ScansTab::Images), None);

    // The same in the tab of a workload, for its images and for its rules.
    let mut own = workload_scans();
    own.rules.clear();
    own.gaps = vec![refused()];
    let page = tab_page(&own, &[]);
    let said = |note: &Note| note.strong.clone();
    assert_eq!(
        said(&page.containers[1].notes[0]),
        words.text(keys::REFUSED)
    );
    let policies = ScanGap {
        read: ScanRead::Policies,
        ..refused()
    };
    own.gaps = vec![policies];
    let page = tab_page(&own, &[]);
    assert_eq!(
        said(&page.containers[1].notes[0]),
        words.text(keys::NO_REPORT)
    );
    let rules = page.rules.expect("a tool");
    assert_eq!(said(&rules.notes[0]), words.text(keys::REFUSED));
}

/// The sentence never says that something has no fix when its report is not read.
#[test]
fn the_sentence_says_what_was_read() {
    let words = catalog();
    let mut own = report();
    for image in &mut own.images {
        image.fixes = None;
    }
    let page = shown(&own, &ScansUi::default());
    assert_eq!(
        page.lede,
        words.text_count(keys::LEDE_SERIOUS, 12, &[]),
        "nothing read whole: how many have some"
    );
    let mut own = report();
    for image in &mut own.images {
        if let Some(fixes) = &mut image.fixes {
            fixes.fixable = counts([0; 4]);
        }
    }
    assert_eq!(
        shown(&own, &ScansUi::default()).lede,
        words.text(keys::LEDE_NO_FIX)
    );
    let mut own = report();
    own.images
        .retain(|image| image.counts.is_none_or(|counts| counts.serious() == 0));
    assert_eq!(
        shown(&own, &ScansUi::default()).lede,
        words.text(keys::LEDE_MINOR)
    );
}

#[test]
fn an_unfolded_image_lists_the_packages_to_update_by_origin() {
    let ui = ScansUi {
        unfolded: Some(Unfolded::Image(CHECKOUT.to_string())),
        ..ScansUi::default()
    };
    let page = shown(&report(), &ui);
    let panel = image(&page, "checkout-api").panel.as_ref().expect("open");
    let origins: Vec<(String, Vec<&str>)> = panel
        .packages
        .iter()
        .map(|own| {
            let rows = own.rows.iter().map(|row| row.name.as_str()).collect();
            (format!("{}{}", own.from.strong, own.from.text), rows)
        })
        .collect();
    assert_eq!(
        origins,
        [
            (
                "Image de base, debian 12.5".to_string(),
                vec!["openssl", "libexpat1", "perl-base"]
            ),
            (
                "Application".to_string(),
                vec!["golang.org/x/crypto", "google.golang.org/grpc"]
            )
        ]
    );
    let flaw = &panel.packages[0].rows[0].flaw;
    assert!(
        flaw.link
            .as_deref()
            .is_some_and(|link| flaw_link(link).is_some())
    );
    assert_eq!(panel.runs.len(), 3);
}

#[test]
fn the_name_of_an_image_is_read_as_its_registry_its_name_and_its_tag() {
    let parts = |image: &str| {
        let (registry, name, tag) = split(image);
        [registry, name, tag]
    };
    assert_eq!(
        parts("ghcr.io/shop/api:2.14.3"),
        ["ghcr.io/shop/", "api", ":2.14.3"]
    );
    assert_eq!(parts("nginx"), ["", "nginx", ""]);
    assert_eq!(
        parts("localhost:5000/api:1"),
        ["localhost:5000/", "api", ":1"]
    );
    let digest = "5b161f051d017e55d358435f295f5e9a297e66158f136321d9b04520ec6c48a3";
    assert_eq!(
        parts(&format!("k8s.io/pause:3.9@sha256:{digest}")),
        ["k8s.io/", "pause", ":3.9@sha256:5b161f051d01…"]
    );
    assert_eq!(
        parts(&format!("pause@sha256:{digest}")),
        ["", "pause", "@sha256:5b161f051d01…"]
    );
}

#[test]
fn the_rules_are_the_policies_then_the_checks_of_trivy() {
    let ui = ScansUi {
        tab: ScansTab::Rules,
        ..ScansUi::default()
    };
    let page = shown(&report(), &ui);
    let sections: Vec<(&str, usize)> = page
        .lines
        .iter()
        .filter_map(|line| match line {
            Line::Section(title, count) => Some((title.as_str(), *count)),
            _ => None,
        })
        .collect();
    assert_eq!(sections, [("Politiques", 4), ("Contrôles de Trivy", 2)]);
    assert!(
        plain_spaces(&page.lede).starts_with("4 politiques"),
        "{}",
        page.lede
    );
    assert!(matches!(page.lines.last(), Some(Line::Left(_, Some(_)))));
    let row = |name: &str| {
        page.lines
            .iter()
            .find_map(|line| match line {
                Line::Rule(row) if row.name == name => Some(row),
                _ => None,
            })
            .expect("the rule")
    };
    assert_eq!(row("KSV-0014").who, "checkout-api, catalog, front…");
    assert_eq!(row("require-requests-limits").tool, "Kyverno");
    assert!(row("require-pod-probes").tag.is_some(), "it only warns");
    // A severity keeps the rules of this one.
    let high = ScansUi {
        floor: Floor::Serious,
        ..ui
    };
    assert_eq!(
        names(&shown(&report(), &high)),
        ["disallow-capabilities-strict", "KSV-0014"]
    );
}

/// Whole reports that could not be read are not "no rule is broken".
#[test]
fn rules_that_were_not_read_are_said() {
    let words = catalog();
    let ui = ScansUi {
        tab: ScansTab::Rules,
        ..ScansUi::default()
    };
    let mut own = report();
    own.rules.clear();
    own.rules_read = kd_api::scans::ScanProgress { read: 3, total: 3 };
    assert_eq!(shown(&own, &ui).lede, words.text(keys::LEDE_NO_RULE));
    own.rules_lost = Some(ScansLost {
        count: 3,
        why: GapWhy::Forbidden,
    });
    let page = shown(&own, &ui);
    assert_eq!(page.lede, words.text(keys::LEDE_RULES_UNREADABLE));
    assert_eq!(page.facts.len(), 2, "how many, and why");
}

/// Each tool alone has its part, and nothing of the other one.
#[test]
fn a_tool_that_is_not_there_has_no_tab() {
    assert_eq!(ScansTab::of(BOTH), [ScansTab::Images, ScansTab::Rules]);
    assert_eq!(ScansTab::of(IMAGES_ONLY), [ScansTab::Images]);
    assert_eq!(ScansTab::of(POLICIES_ONLY), [ScansTab::Rules]);
    assert_eq!(ScansTab::of(ScanTools::default()), []);
    let mut own = report();
    own.tools = POLICIES_ONLY;
    let page = shown(&own, &ScansUi::default());
    assert_eq!(page.tab, ScansTab::Rules, "whatever the tab before");
    // Neither: a sentence, not an empty list. Not known: another one.
    let words = catalog();
    let mut none = ScansReport::default();
    let said = |report: &ScansReport| match self::page(&words, report, &ScansUi::default(), 0) {
        Some(Shown::Nothing(_, note)) => note,
        other => panic!("{other:?}"),
    };
    assert_eq!(said(&none), words.text(keys::EMPTY_NOTE));
    none.tools_unknown = true;
    assert_eq!(said(&none), words.text(keys::TOOLS_UNKNOWN));
    assert_eq!(
        self::page(&words, &reading_report(), &ScansUi::default(), 0),
        None,
        "the first reading is not over"
    );
}

#[test]
fn the_page_asks_when_it_opens_and_stops_when_it_is_left() {
    let mut ui = scans_ui();
    let first = wanted(&ui).expect("open");
    let ask = |namespaces: &[&str]| Command::AskScans {
        namespaces: namespaces.iter().map(ToString::to_string).collect(),
    };
    let open = || Command::OpenScan {
        image: CHECKOUT.to_string(),
    };
    assert_eq!(subscription(None, 7, Some(&first)), [ask(&[])]);
    let sent = (7, first.clone());
    assert_eq!(subscription(Some(&sent), 7, Some(&first)), []);
    assert_eq!(subscription(Some(&sent), 8, Some(&first)), [ask(&[])]);
    ui.scans.unfolded = Some(Unfolded::Image(CHECKOUT.to_string()));
    let next = wanted(&ui).expect("open");
    assert_eq!(subscription(Some(&sent), 7, Some(&next)), [open()]);
    // Other namespaces forget the unfolded image: it is asked for again.
    let sent = (7, next);
    ui.namespace = NamespaceFilter::from_names(["shop".to_string()]);
    let next = wanted(&ui).expect("open");
    assert_eq!(
        subscription(Some(&sent), 7, Some(&next)),
        [ask(&["shop"]), open()]
    );
    ui.screen = Screen::Pods;
    assert_eq!(wanted(&ui), None);
    assert_eq!(subscription(Some(&sent), 7, None), [Command::LeaveScans]);
    assert_eq!(subscription(None, 7, None), []);
}

fn press(ui: &mut UiState, input: &KeyInput) -> Vec<Effect> {
    ui.scans.stops = rows(&report(), ui);
    let pods = crate::fixture::screen_two_pods();
    let outcome = handle_key(
        ui,
        input,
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
            kinds: &scan_kinds(BOTH),
        },
    );
    assert!(outcome.handled, "{input:?}");
    outcome.effects
}

#[test]
fn the_keys_move_unfold_and_open() {
    let mut ui = scans_ui();
    let named = |key: KeyName| KeyInput {
        key,
        ..KeyInput::char("")
    };
    press(&mut ui, &named(KeyName::ArrowRight));
    assert_eq!(
        ui.scans.unfolded,
        Some(Unfolded::Image(CHECKOUT.to_string()))
    );
    // Into the row: the first workload that runs the image, then back out of it.
    press(&mut ui, &KeyInput::char("j"));
    let inside = ui.scans.selected.clone().expect("a row");
    assert!(inside.ends_with("Deployment/checkout/checkout-api"));
    press(&mut ui, &named(KeyName::ArrowLeft));
    assert_eq!(ui.scans.unfolded, None);
    assert_eq!(
        ui.scans.selected,
        Some(Unfolded::Image(CHECKOUT.to_string()).id())
    );
    press(&mut ui, &KeyInput::char("f"));
    assert!(ui.scans.fixable);
    assert_eq!(press(&mut ui, &KeyInput::char("y")), [Effect::CopyScans]);
    assert_eq!(press(&mut ui, &KeyInput::char("r")), refresh());
    press(&mut ui, &KeyInput::char("2"));
    assert_eq!(ui.scans.tab, ScansTab::Rules);
    // Enter on a workload opens it on what the scanners say of it.
    ui.scans = ScansUi {
        unfolded: Some(Unfolded::Image(CHECKOUT.to_string())),
        selected: Some(inside),
        ..ScansUi::default()
    };
    press(&mut ui, &named(KeyName::Enter));
    let detail = ui.detail.as_ref().expect("opened");
    assert_eq!(detail.key, key("Deployment", "checkout", "checkout-api"));
    assert_eq!(detail.tab, DetailTab::Scans);
}

/// What the scanners say of a kind without images opens where every object does.
#[test]
fn an_object_that_runs_nothing_opens_on_its_overview() {
    let mut ui = scans_ui();
    let ingress = ObjectKey::namespaced(
        Kind::Resource(ResourceId::of("networking.k8s.io", "ingresses")),
        "shop",
        "front",
    );
    open(&mut ui, "row", ingress, &scan_kinds(BOTH));
    assert_eq!(
        ui.detail.as_ref().map(|detail| detail.tab),
        Some(DetailTab::Overview)
    );
}

#[test]
fn the_page_is_copied_as_tasks_with_nothing_the_cluster_wrote_left_raw() {
    let words = catalog();
    let mut own = report();
    own.rules[0].objects[0].message = "a [link](https://evil.example) <b>".to_string();
    let copied = copy::markdown(
        &words,
        &own,
        &ScansUi::default(),
        Some("prod-eu"),
        SCANS_NOW,
    )
    .expect("a page");
    let copied = plain_spaces(&copied);
    assert!(
        copied.starts_with("# Résultats des scans: Images\n\n"),
        "{copied}"
    );
    assert!(copied.contains("**prod-eu**"));
    assert!(copied.contains("- [ ] `ghcr.io/shop/checkout-api:2.14.3`"));
    assert!(copied.contains("`openssl` `3.0.11-1` → `3.0.14-1` (CVE-2026-31789)"));
    // Without a report: said, and never as something done.
    assert!(copied.contains("## Sans rapport (2)"));
    assert!(!copied.contains("[x]"));
    let rules = ScansUi {
        tab: ScansTab::Rules,
        ..ScansUi::default()
    };
    let copied = copy::markdown(&words, &own, &rules, None, SCANS_NOW).expect("a page");
    assert!(copied.contains("- [ ] `require-requests-limits`"));
    assert!(!copied.contains("[link](https://evil.example)"), "{copied}");
    assert!(!copied.contains("<b>"));
    assert_eq!(
        copy::markdown(&words, &reading_report(), &rules, None, SCANS_NOW),
        None
    );
}

// ---------------------------------------------------------------- the tab

fn tab_page(scans: &WorkloadScans, open: &[&str]) -> tab::TabPage {
    let open = open.iter().map(ToString::to_string).collect();
    tab::page(&catalog(), scans, &open, SCANS_NOW).expect("read")
}

#[test]
fn a_container_shows_its_critical_ones_with_a_fix_then_folds_the_rest() {
    let page = tab_page(&workload_scans(), &["api/no-fix"]);
    let api = &page.containers[0];
    assert_eq!(api.rows.len(), 8);
    assert_eq!(api.rows[0].flaw.id, "CVE-2026-31789");
    assert!(api.rows[7].package.ends_with(" ×2"), "two copies");
    let said: Vec<String> = api
        .folds
        .iter()
        .map(|fold| plain_spaces(&fold.title))
        .collect();
    // 19 have a fix, and the 8 rows are 9 of them.
    assert!(said[0].starts_with("10 "), "{said:?}");
    assert!(said[1].starts_with("2 "), "{said:?}");
    assert!(said[2].starts_with("118 "), "{said:?}");
    let no_fix = &api.folds[1];
    assert!(no_fix.open);
    assert_eq!(no_fix.rows.len(), 2);
    assert_eq!(no_fix.rows[0].fixed, "–");
    assert_eq!(no_fix.more, None);
    assert!(api.folds[0].rows.is_empty(), "folded");
    let envoy = &page.containers[1];
    assert_eq!(envoy.notes[0].strong, catalog().text(keys::NO_REPORT));
    assert!(envoy.rows.is_empty() && envoy.folds.is_empty());
}

#[test]
fn the_tab_says_what_it_does_not_know() {
    let words = catalog();
    let mut own = workload_scans();
    // Nobody wrote about its rules: not "no rule is broken".
    own.rules.clear();
    let rules = |own: &WorkloadScans| tab_page(own, &[]).rules.expect("a tool");
    assert_eq!(
        rules(&own).notes,
        [plain(words.text(keys::NO_BROKEN_RULE))],
        "a report was found, without one"
    );
    own.found = ScanTools::default();
    assert_eq!(rules(&own).notes[0].strong, words.text(keys::NO_REPORT));
    // Nothing runs, and nothing is known of it.
    own.containers.clear();
    let page = tab_page(&own, &[]);
    assert_eq!(
        page.nothing.map(|note| note.strong),
        Some(words.text(keys::NO_REPORT))
    );
    // Kyverno alone says nothing of the images, and the tab does not either.
    own.tools = POLICIES_ONLY;
    let page = tab_page(&own, &[]);
    assert!(page.nothing.is_none() && page.containers.is_empty());
    own.tools = IMAGES_ONLY;
    assert!(tab_page(&own, &[]).rules.is_none());
    own.read_at = None;
    assert_eq!(tab::page(&words, &own, &BTreeSet::new(), SCANS_NOW), None);
    let mut own = workload_scans();
    own.containers[0].finding = ContainerFinding::Unreadable(GapWhy::TooMuch);
    let page = tab_page(&own, &[]);
    assert_eq!(
        page.containers[0].notes[0].strong,
        words.text(keys::WHOLE_FAILED)
    );
}

#[test]
fn the_tab_reads_when_it_opens_and_is_forgotten_when_it_is_left() {
    let mut ui = tab_ui();
    let object = key("Deployment", "checkout", "checkout-api");
    assert_eq!(tab::wanted(&ui), Some(&object));
    let ask = Command::AskWorkloadScans {
        key: Some(object.clone()),
    };
    let sent = (3, object.clone());
    assert_eq!(
        tab::subscription(None, 3, Some(&object)),
        Some((ask.clone(), Some(sent.clone())))
    );
    assert_eq!(tab::subscription(Some(&sent), 3, Some(&object)), None);
    assert!(tab::subscription(Some(&sent), 4, Some(&object)).is_some());
    ui.detail.as_mut().expect("a detail").tab = DetailTab::Overview;
    assert_eq!(tab::wanted(&ui), None);
    assert_eq!(
        tab::subscription(Some(&sent), 3, None),
        Some((Command::AskWorkloadScans { key: None }, None))
    );
    assert_eq!(tab::subscription(None, 3, None), None);
    // A line unfolds, and folds again.
    tab::toggle(&mut ui, "api/minor");
    assert!(
        ui.detail
            .as_ref()
            .is_some_and(|detail| detail.scans.contains("api/minor"))
    );
    tab::toggle(&mut ui, "api/minor");
    assert!(
        ui.detail
            .as_ref()
            .is_some_and(|detail| detail.scans.is_empty())
    );
    assert_eq!(ui.focus, Region::Detail);
}
