//! The page "Compliance" without drawing: its rows, its keys, its copy, and its orders.

use kd_api::ObjectKey;
use kd_api::compliance::{
    ComplianceGap, ComplianceTools, ExceptionFor, ExceptionPlace, KYVERNO_GROUP, KYVERNO_OLD_GROUP,
    MAX_REASON_CHARS, ModeFixed, PolicyFamily, PolicyMode, PolicyOrder, PolicyUnknown,
};
use kd_api::upgrade::GapWhy;
use kd_api::view::NamespaceFilter;

use super::order::{
    ExceptDialog, NewRule, PolicyDialog, except_block, family_name, mode_block, mode_items,
    move_model, new_families, open_except, open_new, open_yaml, order_text, submit_except,
};
use super::*;
use crate::fixture::compliance::{
    COMPLIANCE_NOW, EVERY_TOOL, REQUESTS, compliance_kinds, compliance_ui, facts, new_exception,
    reading_report, report, rule_key, rule_ui, stops as fixture_stops,
};
use crate::keys::handle_key;
use crate::state::Region;

const OLD: PolicyFamily = PolicyFamily::KyvernoOld;

fn catalog() -> Catalog {
    Catalog::french_utc()
}

fn shown(report: &ComplianceReport, ui: &ComplianceUi) -> Page {
    page(&catalog(), report, ui, COMPLIANCE_NOW)
        .and_then(Shown::page)
        .expect("the page")
}

fn plain(text: &str) -> String {
    text.replace(['\u{a0}', '\u{202f}'], " ")
}

/// Each line of `page`: the title of a section, the name of a row.
fn outline(page: &Page) -> Vec<String> {
    let line = |line: &Line| match line {
        Line::Section(title, count) => Some(plain(&format!("# {title} {count}"))),
        Line::Rule(row) => Some(row.name.clone()),
        Line::Debtor(row) => Some(row.name.clone()),
        Line::Check(row) => Some(row.name.clone()),
        Line::Fold(fold) => Some(format!("> {:?} {}", fold.group, fold.count)),
        Line::Text(_) | Line::Left(..) => None,
    };
    page.lines.iter().filter_map(line).collect()
}

fn row<'a>(page: &'a Page, name: &str) -> &'a PolicyRow {
    page.lines
        .iter()
        .find_map(|line| match line {
            Line::Rule(row) if row.name == name => Some(&**row),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no row {name}"))
}

fn named<'a>(report: &'a ComplianceReport, name: &str) -> &'a PolicyRule {
    report
        .rules
        .iter()
        .find(|rule| rule.key.name == name)
        .expect("a rule")
}

#[test]
fn a_rule_is_where_it_asks_for_work() {
    let page = shown(&report(), &ComplianceUi::default());
    assert_eq!(
        outline(&page),
        [
            "# Pas respectées 6",
            "allowed-registries",
            "require-app-label",
            "require-pod-probes",
            REQUESTS,
            "required-owner",
            "disallow-latest-tag",
            "# Pas prêtes ou pas appliquées 1",
            "check-image-signature",
            "# On ne sait pas 2",
            "restrict-node-port",
            "block-external-ips",
            "# Respectées 2",
            "disallow-privileged",
            "disallow-host-path",
            "> Changes 1",
            "> Checks 1",
        ]
    );
    // A rule nobody knows about has a reason, never a zero.
    let unknown = row(&page, "restrict-node-port");
    assert!(unknown.why && unknown.count.is_none());
    assert_eq!(row(&page, "check-image-signature").mode.look, Look::Off);
    // Violations and objects are not the same thing, and keep their word.
    let unit = |name: &str| {
        row(&page, name)
            .count
            .as_ref()
            .expect("a count")
            .unit
            .clone()
    };
    assert_eq!(unit("required-owner"), "violations");
    assert_eq!(unit(REQUESTS), "objets");
}

#[test]
fn a_filter_keeps_the_strongest_mode_and_drops_what_has_none() {
    let ui = ComplianceUi {
        keep: Keep::Mode(PolicyMode::Block),
        ..ComplianceUi::default()
    };
    let names = outline(&shown(&report(), &ui)).join(" ");
    // A part of it blocks.
    assert!(names.contains("require-app-label"));
    assert!(!names.contains(REQUESTS), "{names}");
    assert!(!names.contains('>'), "what has no mode is out: {names}");
}

#[test]
fn a_number_that_nobody_knows_is_not_a_zero() {
    let read = report();
    assert_eq!(tab_count(&read, ComplianceTab::Rules), Some(12));
    assert_eq!(tab_count(&reading_report(), ComplianceTab::Rules), None);
    let refused = ComplianceReport {
        rules: Vec::new(),
        rules_total: 0,
        debtors: Vec::new(),
        debtors_total: 0,
        gaps: vec![ComplianceGap {
            read: ComplianceRead::Rules,
            resource: "clusterpolicies.kyverno.io".to_string(),
            why: GapWhy::Forbidden,
            namespace: None,
            command: Some("kubectl auth can-i list clusterpolicies.kyverno.io".to_string()),
            user: None,
        }],
        ..report()
    };
    assert_eq!(tab_count(&refused, ComplianceTab::Rules), None);
    let page = shown(&refused, &ComplianceUi::default());
    assert_eq!(page.gaps.len(), 1);
    let said = plain(&page.lede).to_lowercase();
    assert!(!said.contains("respect"), "{said}");
    let zero = |report: &ComplianceReport| {
        let page = shown(report, &ComplianceUi::default());
        page.facts.iter().any(|fact| fact.starts_with("0 "))
    };
    assert!(!zero(&refused), "nobody counted the rules");
    let none = ComplianceReport {
        gaps: Vec::new(),
        ..refused
    };
    assert!(zero(&none), "they were read, and there is none");
}

#[test]
fn a_workload_says_what_blocks_it_first() {
    let mut ui = ComplianceUi {
        tab: ComplianceTab::Who,
        ..ComplianceUi::default()
    };
    let page = shown(&report(), &ui);
    let lines = outline(&page);
    let at = |name: &str| lines.iter().position(|line| line == name).expect("a line");
    assert!(at("# checkout 4") < at("# monitoring 1") && at("# monitoring 1") < at("# orders 3"));
    let debtor = |page: &Page, name: &str| {
        let found = page.lines.iter().find_map(|line| match line {
            Line::Debtor(row) if row.name == name => Some((**row).clone()),
            _ => None,
        });
        found.expect("a workload")
    };
    let export = debtor(&page, "nightly-export");
    assert_eq!(
        export.breaks[0],
        (Look::Block, "require-app-label".to_string())
    );
    assert_eq!(
        export.breaks[1],
        (Look::Warn, "require-pod-probes".to_string())
    );
    assert_eq!((export.breaks.len(), &export.panel), (4, &None));

    ui.unfolded = Some(export.on.clone());
    let panel = debtor(&shown(&report(), &ui), "nightly-export").panel;
    let panel = panel.expect("its rules");
    assert_eq!(
        panel[0].says,
        "The label app.kubernetes.io/name is missing."
    );
    assert!(panel.iter().all(|debt| debt.except));
}

/// Without an object there is no order to explain.
#[test]
fn a_list_without_an_object_says_no_order() {
    let ui = ComplianceUi {
        tab: ComplianceTab::Who,
        ..ComplianceUi::default()
    };
    let order = catalog().text(keys::FACT_ORDER);
    assert!(shown(&report(), &ui).facts.contains(&order));
    let none = ComplianceReport {
        debtors: Vec::new(),
        debtors_total: 0,
        ..report()
    };
    assert!(!shown(&none, &ui).facts.contains(&order));
}

/// Once every report is read, "not yet" would promise an answer that does not come.
#[test]
fn a_namespace_that_no_report_speaks_of_is_told_so() {
    let silent = |namespaces: &[&str], why: PolicyUnknown| {
        let mut silent = ComplianceReport {
            namespaces: namespaces.iter().map(ToString::to_string).collect(),
            debtors: Vec::new(),
            debtors_total: 0,
            reports_read: Default::default(),
            ..report()
        };
        silent.rules.retain(|rule| rule.family == OLD);
        for rule in &mut silent.rules {
            rule.finding = PolicyFinding::Unknown(why);
        }
        silent
    };
    let read = catalog().text(keys::FACT_ALL_READ);
    let not_yet = catalog().text(keys::LEDE_UNKNOWN);
    for tab in [ComplianceTab::Rules, ComplianceTab::Who] {
        let ui = ComplianceUi {
            tab,
            ..ComplianceUi::default()
        };
        for (namespaces, title) in [
            (&["kd-it-app"][..], "Aucun rapport ne parle de kd-it-app"),
            (
                &["kd-it-app", "web"],
                "Aucun rapport ne parle de ces 2 namespaces",
            ),
        ] {
            let page = shown(&silent(namespaces, PolicyUnknown::NoReport), &ui);
            assert_eq!(plain(&page.lede), title);
            assert!(page.facts.contains(&read), "{:?}", page.facts);
        }
        // The whole cluster, reports that are read, and rules that an audit has yet to look at.
        for (namespaces, why) in [
            (&[][..], PolicyUnknown::NoReport),
            (&["web"], PolicyUnknown::Reading),
            (&["web"], PolicyUnknown::NeverAudited),
        ] {
            let page = shown(&silent(namespaces, why), &ui);
            assert_eq!(page.lede, not_yet, "{why:?}");
            assert!(!page.facts.contains(&read), "{:?}", page.facts);
        }
    }
}

#[test]
fn no_tool_has_no_page() {
    let none = ComplianceReport {
        read_at: Some(COMPLIANCE_NOW),
        ..ComplianceReport::default()
    };
    let shown = page(&catalog(), &none, &ComplianceUi::default(), COMPLIANCE_NOW);
    assert!(matches!(shown, Some(Shown::Nothing(..))));
}

#[test]
fn the_page_asks_when_it_opens_and_stops_when_it_is_left() {
    let kinds = compliance_kinds(EVERY_TOOL);
    let mut ui = UiState::default();
    assert_eq!(wanted(&ui, &kinds), None);
    assert_eq!(subscription(None, 4, None), None, "nothing was asked");
    // The detail of a rule needs it from any page; that of a workload does not.
    let detail = rule_ui(OLD, REQUESTS).detail;
    ui.detail = detail;
    assert!(wanted(&ui, &kinds).is_some());
    ui.detail.as_mut().expect("the detail").key =
        crate::fixture::scans::key("Deployment", "web", "front");
    assert_eq!(wanted(&ui, &kinds), None);

    ui.detail = None;
    ui.screen = Screen::Compliance;
    let all = wanted(&ui, &kinds).expect("the page asks");
    let ask = subscription(None, 4, Some(&all));
    assert!(matches!(ask, Some(Command::AskCompliance { namespaces }) if namespaces.is_empty()));
    let sent = (4, all.clone());
    assert_eq!(subscription(Some(&sent), 4, Some(&all)), None, "once");
    assert!(subscription(Some(&sent), 5, Some(&all)).is_some(), "again");
    ui.namespace = NamespaceFilter::one("orders");
    let one = wanted(&ui, &kinds).expect("the page asks");
    assert_eq!(one.namespaces, ["orders"]);
    assert!(subscription(Some(&sent), 4, Some(&one)).is_some());
    assert_eq!(
        subscription(Some(&sent), 4, None),
        Some(Command::LeaveCompliance)
    );
}

fn press(ui: &mut UiState, input: &KeyInput) -> Vec<Effect> {
    let pods = crate::fixture::screen_two_pods();
    ui.compliance.stops = fixture_stops(&report(), ui);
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
            kinds: &compliance_kinds(EVERY_TOOL),
        },
    );
    assert!(outcome.handled, "{input:?}");
    outcome.effects
}

#[test]
fn the_keys_move_unfold_and_open() {
    let mut ui = compliance_ui();
    press(&mut ui, &KeyInput::char("j"));
    let second = rule_key(OLD, "require-app-label");
    assert_eq!(ui.compliance.selected, Some(rule_id(&second)));
    press(&mut ui, &KeyInput::plain(KeyName::Enter));
    assert_eq!(ui.detail.as_ref().map(|detail| &detail.key), Some(&second));
    press(&mut ui, &KeyInput::plain(KeyName::Escape));
    assert_eq!((ui.detail.is_none(), ui.focus), (true, Region::Table));
    assert_eq!(
        ui.compliance.selected,
        Some(rule_id(&second)),
        "back on its row"
    );

    // The last line folds the checks of Trivy.
    press(&mut ui, &KeyInput::plain(KeyName::End));
    press(&mut ui, &KeyInput::plain(KeyName::ArrowRight));
    assert!(ui.compliance.groups.contains(&Group::Checks));

    press(&mut ui, &KeyInput::char("2"));
    assert_eq!(ui.compliance.tab, ComplianceTab::Who);
    press(&mut ui, &KeyInput::plain(KeyName::ArrowRight));
    let on = ui.compliance.unfolded.clone().expect("a workload");
    press(&mut ui, &KeyInput::char("j"));
    assert_ne!(ui.compliance.selected, Some(on.id()), "inside of it");
    press(&mut ui, &KeyInput::plain(KeyName::ArrowLeft));
    assert_eq!(ui.compliance.selected, Some(on.id()));
    assert_eq!(ui.compliance.unfolded, None);

    assert_eq!(
        press(&mut ui, &KeyInput::char("y")),
        [Effect::CopyCompliance]
    );
    let again = press(&mut ui, &KeyInput::char("r"));
    assert!(matches!(
        again.as_slice(),
        [Effect::Send {
            command: Command::RefreshCompliance,
            ..
        }]
    ));
}

/// X1: with none of the scanners a workload has no tab for them, and nothing would ever fill it.
#[test]
fn a_workload_opens_on_its_scans_only_where_a_tool_writes_them() {
    let front = crate::fixture::scans::key("Deployment", "web", "front");
    let tab = |tools: ComplianceTools| {
        let mut ui = UiState::default();
        open_object(&mut ui, "row", front.clone(), &compliance_kinds(tools));
        ui.detail.expect("the detail").tab
    };
    let gatekeeper = ComplianceTools {
        gatekeeper: true,
        ..ComplianceTools::default()
    };
    assert_eq!(tab(gatekeeper), DetailTab::Overview);
    let reports = ComplianceTools {
        reports: true,
        ..gatekeeper
    };
    assert_eq!(tab(reports), DetailTab::Scans);
    let trivy = ComplianceTools {
        checks: true,
        ..gatekeeper
    };
    assert_eq!(tab(trivy), DetailTab::Scans);
}

#[test]
fn a_rule_asked_by_its_name_opens_once_the_rules_are_read() {
    let mut ui = UiState::default();
    find(&mut ui, REQUESTS);
    assert_eq!(ui.screen, Screen::Compliance);
    assert!(settle(&mut ui, Some(&reading_report())).is_empty());
    assert!(ui.detail.is_none(), "not read yet");
    settle(&mut ui, Some(&report()));
    let opened = ui.detail.as_ref().map(|detail| detail.key.clone());
    assert_eq!(opened, Some(rule_key(OLD, REQUESTS)));
    assert_eq!(ui.compliance.finding, None, "once");

    // Two rules with this name: the first one is shown, none is opened.
    let mut twice = report();
    let other = PolicyRule {
        key: rule_key(PolicyFamily::Kyverno, REQUESTS),
        ..named(&twice, REQUESTS).clone()
    };
    twice.rules.push(other);
    let mut ui = UiState::default();
    find(&mut ui, REQUESTS);
    let effects = settle(&mut ui, Some(&twice));
    assert!(ui.detail.is_none());
    let first = rule_id(&rule_key(OLD, REQUESTS));
    assert_eq!(effects, [Effect::RevealIssue(first)]);

    // A step of "Why?" names it: opening the step opens the rule.
    let mut ui = UiState::default();
    let step = named_rule(REQUESTS);
    crate::drawer::open_object(&mut ui, None, step, DetailTab::Overview);
    assert_eq!((ui.screen, ui.detail.is_none()), (Screen::Compliance, true));
    settle(&mut ui, Some(&report()));
    assert!(ui.detail.is_some());

    // Another page meanwhile: it is forgotten.
    let mut ui = UiState::default();
    find(&mut ui, REQUESTS);
    ui.screen = Screen::Pods;
    settle(&mut ui, Some(&report()));
    assert!(ui.detail.is_none() && ui.compliance.finding.is_none());
}

#[test]
fn the_page_is_copied_as_tasks_with_nothing_the_cluster_wrote_left_raw() {
    let mut hostile = report();
    let rule = hostile
        .rules
        .iter_mut()
        .find(|rule| rule.key.name == REQUESTS)
        .expect("the rule");
    rule.title = "<img src=x> [a](https://evil.example)\u{202e}".to_string();
    rule.objects[0].message = "| `x` |\n# title".to_string();
    let copy = |ui: &ComplianceUi| {
        let text = copy::markdown(&catalog(), &hostile, ui, Some("shop"), COMPLIANCE_NOW);
        plain(&text.expect("something to copy"))
    };
    let rules = copy(&ComplianceUi::default());
    assert!(rules.starts_with("# Conformité: Règles\n"), "{rules}");
    assert!(rules.contains("- [ ] `require-requests-limits`"), "{rules}");
    assert!(rules.contains("- `disallow-privileged`"), "nothing to do");
    for raw in [" <img", "[a](https", "\u{202e}", "\n# title"] {
        assert!(!rules.contains(raw), "{raw:?} in {rules}");
    }
    let who = copy(&ComplianceUi {
        tab: ComplianceTab::Who,
        ..ComplianceUi::default()
    });
    assert!(who.contains("- [ ] CronJob `nightly-export`"), "{who}");
    assert!(who.contains("require-app-label"));
    assert!(who.contains("**shop**, lu le"), "{who}");
    // Nothing could be read: the moment is the one of the try.
    let tried = ComplianceReport {
        nothing_read: true,
        ..report()
    };
    let ui = ComplianceUi::default();
    let tried = copy::markdown(&catalog(), &tried, &ui, Some("shop"), COMPLIANCE_NOW);
    let tried = tried.expect("something to copy");
    assert!(tried.contains("**shop**, essayé le"), "{tried}");
    let reading = copy::markdown(
        &catalog(),
        &reading_report(),
        &ComplianceUi::default(),
        None,
        COMPLIANCE_NOW,
    );
    assert_eq!(reading, None);
}

// ---------------------------------------------------------------- a rule opened

fn card(rule: &PolicyRule) -> rule::Card {
    rule::card(&catalog(), &report(), rule, COMPLIANCE_NOW)
}

/// The title counts who does not respect the rule, and the sentence what the audit counted.
#[test]
fn the_title_of_a_table_counts_its_rows_not_the_violations() {
    let report = report();
    let owner = card(named(&report, "required-owner"));
    assert_eq!((owner.total, owner.breakers.len()), (6, 6));
    assert_eq!(owner.more, Some(catalog().text(keys::FACT_CUT)));
    assert!(owner.lede.contains("134 violations"), "{}", owner.lede);

    let requests = card(named(&report, REQUESTS));
    assert_eq!((requests.total, requests.more), (8, None));
}

/// An audit can list more objects than the page has rows.
#[test]
fn the_objects_an_audit_lists_are_counted_without_a_row_too() {
    let mut rule = named(&report(), "allowed-registries").clone();
    rule.finding = PolicyFinding::Violations {
        total: 150,
        listed: 150,
        objects: 142,
        cut: false,
        at: Some(COMPLIANCE_NOW),
    };
    let more = Some("Et 140 autres objets.".to_string());
    let shown = card(&rule);
    assert_eq!((shown.total, &shown.more), (142, &more));
    let now = block_text(Some(&rule), true)
        .breaking
        .expect("who breaks it");
    assert_eq!(now.more, more);
}

/// Each one has a button that deletes it.
#[test]
fn two_exceptions_that_only_their_yaml_says_are_told_by_their_names() {
    use kd_api::compliance::{ExceptionCovers, ExceptionWorks, PolicyException};
    let kind = rule_key(PolicyFamily::Kyverno, "x").kind;
    let own = |name: &str, covers: ExceptionCovers| PolicyException {
        key: Some(ObjectKey::namespaced(kind, "security", name)),
        covers,
        reason: String::new(),
        ends_at: None,
        works: ExceptionWorks::Yes,
        also_for: Vec::new(),
    };
    let mut rule = named(&report(), REQUESTS).clone();
    rule.exceptions = vec![
        own("excused", ExceptionCovers::Written),
        own("expired", ExceptionCovers::Written),
        own("all", ExceptionCovers::Everything),
    ];
    let first: Vec<Option<String>> = card(&rule)
        .exceptions
        .expect("its exceptions")
        .into_iter()
        .map(|own| own.notes.into_iter().next())
        .collect();
    let names = ["security/excused", "security/expired", "security/all"];
    assert_eq!(first, names.map(|name| Some(name.to_string())));
}

#[test]
fn a_rule_of_the_namespaces_with_a_label_is_not_said_to_look_at_all() {
    let mut rule = named(&report(), REQUESTS).clone();
    rule.targets.by_labels = true;
    let mut namespaces = |only: &[&str], but: &[&str]| {
        let own = |names: &[&str]| names.iter().map(|name| name.to_string()).collect();
        rule.targets.namespaces = own(only);
        rule.targets.excluded = own(but);
        card(&rule).targets.pop().expect("the namespaces").1
    };
    let labels = "choisis par leurs labels";
    assert_eq!(namespaces(&[], &[]), labels);
    assert_eq!(namespaces(&[], &["dev"]), format!("{labels}, sauf dev"));
    let both = format!("web, des namespaces {labels}");
    assert_eq!(namespaces(&["web"], &[]), both);
}

// ---------------------------------------------------------------- the orders

#[test]
fn a_mode_that_cannot_change_says_why() {
    let report = report();
    let requests = named(&report, REQUESTS);
    assert_eq!(mode_block(requests), None);
    let items = mode_items(&catalog(), requests);
    let modes: Vec<(PolicyMode, bool)> = items
        .iter()
        .map(|item| (item.mode, item.now.is_some()))
        .collect();
    assert_eq!(
        modes,
        [(PolicyMode::Block, false), (PolicyMode::Observe, true)]
    );
    // Parts of it have another one: none is "now".
    let label = mode_items(&catalog(), named(&report, "require-app-label"));
    assert!(label.iter().all(|item| item.now.is_none()));

    let mut fixed = requests.clone();
    fixed.fixed = Some(ModeFixed::NotApplied);
    assert_eq!(mode_block(&fixed), Some(keys::FIXED_NOT_APPLIED));
    assert_eq!(except_block(&report, &fixed), Some(keys::FIXED_NOT_APPLIED));
    fixed.fixed = None;
    fixed.offers = Vec::new();
    assert_eq!(mode_block(&fixed), Some(keys::FIXED_UNKNOWN));
}

/// The words of somebody are between the quotes of the language of the page.
#[test]
fn the_reason_of_an_exception_is_quoted_as_the_language_does() {
    use kd_catalog::Locale;
    let report = report();
    let reason = |locale| {
        let catalog = catalog().with_locale(locale);
        let card = rule::card(&catalog, &report, named(&report, REQUESTS), COMPLIANCE_NOW);
        let exceptions = card.exceptions.expect("its exceptions");
        exceptions[0].reason.clone().expect("a reason")
    };
    const WRITTEN: &str = "Remplacé en mars, voir OPS-412";
    for (locale, quoted) in [
        (Locale::En, format!("“{WRITTEN}”")),
        (Locale::Fr, format!("«\u{a0}{WRITTEN}\u{a0}»")),
        (Locale::Es, format!("«{WRITTEN}»")),
        (Locale::De, format!("„{WRITTEN}“")),
        (Locale::Pt, format!("“{WRITTEN}”")),
    ] {
        assert_eq!(reason(locale), quoted, "{locale}");
    }
}

#[test]
fn an_exception_is_offered_where_the_engine_takes_it() {
    let mut report = report();
    let requests = named(&report, REQUESTS).clone();
    assert_eq!(except_block(&report, &requests), None);
    for engine in &mut report.engines {
        engine.exceptions_old = ExceptionPlace::Off;
    }
    assert_eq!(except_block(&report, &requests), Some(keys::EXCEPT_OFF));
    // A constraint holds its own.
    let owner = named(&report, "required-owner");
    assert_eq!(except_block(&report, owner), None);
}

#[test]
fn the_form_of_an_exception_asks_for_one_object_and_a_reason() {
    let report = report();
    let front = ExceptionFor {
        namespace: "web".to_string(),
        workload: Some(("Deployment".to_string(), "front".to_string())),
    };
    let whole = ExceptionFor {
        namespace: "web".to_string(),
        workload: None,
    };
    let mut form = ExceptDialog::new(named(&report, REQUESTS), Some(front.clone()));
    assert_eq!(form.target(), Some(front.clone()));
    assert_eq!(form.order(), None, "no reason");
    form.reason = "x".repeat(MAX_REASON_CHARS + 1);
    assert_eq!(form.order(), None, "too long");
    form.reason = "  OPS-412  ".to_string();
    form.whole = true;
    let order = PolicyOrder::Except {
        target: whole.clone(),
        reason: "OPS-412".to_string(),
    };
    assert_eq!(form.order(), Some(order));

    // Typed by hand: no name means the whole namespace, and no namespace means nothing.
    let mut form = ExceptDialog::new(named(&report, REQUESTS), None);
    assert_eq!(form.target(), None);
    form.namespace = " web ".to_string();
    assert_eq!(form.target(), Some(whole.clone()));
    form.name = "front".to_string();
    assert_eq!(form.target(), Some(front.clone()));

    // Gatekeeper only leaves out namespaces.
    let form = ExceptDialog::new(named(&report, "required-owner"), Some(front));
    assert_eq!(form.target(), Some(whole));
}

#[test]
fn a_form_asks_for_the_popup_once_complete() {
    let report = report();
    let mut ui = rule_ui(OLD, REQUESTS);
    open_except(&mut ui, named(&report, REQUESTS), None);
    assert_eq!(submit_except(&mut ui.protected), None);
    assert!(ui.protected.policy.is_some(), "still open");
    if let Some(PolicyDialog::Except(form)) = ui.protected.policy.as_deref_mut() {
        form.namespace = "web".to_string();
        form.reason = "OPS-412".to_string();
    }
    let command = submit_except(&mut ui.protected);
    assert!(matches!(
        command,
        Some(Command::RequestProtectedAction { .. })
    ));
    assert!(ui.protected.policy.is_none());
}

#[test]
fn a_new_rule_never_replaces_a_text_being_written() {
    let kinds = compliance_kinds(EVERY_TOOL);
    let open = |ui: &mut UiState, family: PolicyFamily, model: usize| {
        ui.protected.policy = Some(Box::new(PolicyDialog::New(NewRule { family, model: 0 })));
        move_model(&mut ui.protected, isize::try_from(model).expect("small"));
        open_yaml(ui, &kinds);
        let create = ui.protected.create.as_ref().expect("the editor");
        create.draft.as_str().to_string()
    };
    let mut ui = compliance_ui();
    let text = open(&mut ui, PolicyFamily::Kyverno, 0);
    assert!(text.contains("kind: ValidatingPolicy"), "{text}");
    assert!(text.contains("Audit"), "it observes: {text}");
    let other = open(&mut ui, PolicyFamily::Kyverno, 1);
    assert_eq!(other, text, "the first one is still there");

    let first = open(&mut compliance_ui(), OLD, 0);
    assert!(first.contains("kind: ClusterPolicy"), "{first}");
}

/// X18: the models are those of each family the cluster serves.
#[test]
fn a_new_rule_is_of_a_family_the_cluster_serves() {
    use PolicyFamily::{Gatekeeper, Kyverno};
    let kinds = compliance_kinds(EVERY_TOOL);
    let without = |group: &str| {
        let mut kinds = kinds.clone();
        kinds.kinds.retain(|kind| kind.group != group);
        new_families(&report(), &kinds)
    };
    let named = |families: Vec<PolicyFamily>| {
        let name = |family: &PolicyFamily| (*family, family_name(*family, &families));
        families.iter().map(name).collect::<Vec<_>>()
    };
    assert_eq!(
        named(new_families(&report(), &kinds)),
        [
            (Kyverno, "policies.kyverno.io"),
            (OLD, "kyverno.io"),
            (Gatekeeper, "Gatekeeper"),
        ]
    );
    // One family of a tool has its name.
    let first = [(OLD, "Kyverno"), (Gatekeeper, "Gatekeeper")];
    assert_eq!(named(without(KYVERNO_GROUP)), first);
    let second = [(Kyverno, "Kyverno"), (Gatekeeper, "Gatekeeper")];
    assert_eq!(named(without(KYVERNO_OLD_GROUP)), second);

    let mut ui = compliance_ui();
    open_new(&mut ui, &report(), &kinds);
    let form = NewRule {
        family: Kyverno,
        model: 0,
    };
    let opened = ui.protected.policy.as_deref();
    assert_eq!(opened, Some(&PolicyDialog::New(form)));
}

fn block_text(rule: Option<&PolicyRule>, read: bool) -> super::order::OrderText {
    let report = report();
    let own = facts(named(&report, REQUESTS));
    let order = PolicyOrder::SetMode {
        mode: PolicyMode::Block,
    };
    order_text(&catalog(), &report, &order, read.then_some(&own), rule)
}

#[test]
fn to_block_says_what_would_be_refused() {
    let report = report();
    let requests = named(&report, REQUESTS);
    let text = block_text(Some(requests), true);
    let now = text.breaking.expect("who breaks it");
    assert!(now.title.contains('8'), "{}", now.title);
    assert_eq!((now.objects.len(), now.more), (8, None));
    assert_eq!(now.objects[0].0, "cache-redis");
    assert!(text.notes[0].contains("policies"), "Argo CD puts it back");

    // More than what is listed.
    let mut more = requests.clone();
    more.finding = PolicyFinding::Objects {
        total: 60,
        whole: true,
    };
    let now = block_text(Some(&more), true).breaking.expect("some");
    assert!(now.more.expect("the others").contains("52"));

    // What nobody knows is said, and is not "nothing".
    let nobody = |finding: PolicyFinding| {
        let mut rule = requests.clone();
        rule.finding = finding;
        rule.objects = Vec::new();
        block_text(Some(&rule), true)
            .breaking
            .expect("a sentence")
            .title
    };
    let respected = nobody(PolicyFinding::Respected { at: None });
    let unknown = nobody(PolicyFinding::Unknown(PolicyUnknown::NoReport));
    assert_ne!(respected, unknown);

    // Before the host read the rule, the popup still names them.
    let early = block_text(Some(requests), false);
    assert_eq!(early.breaking.expect("the same").objects.len(), 8);
    assert!(early.notes.is_empty());
}

#[test]
fn an_exception_says_what_it_makes_and_that_nothing_undoes_it() {
    let report = report();
    let mut own = facts(named(&report, REQUESTS));
    own.creates = Some(new_exception());
    let order = PolicyOrder::Except {
        target: ExceptionFor {
            namespace: "web".to_string(),
            workload: Some(("Deployment".to_string(), "front".to_string())),
        },
        reason: "OPS-412".to_string(),
    };
    let text = order_text(&catalog(), &report, &order, Some(&own), None);
    let values: Vec<(&str, Option<&str>)> = text
        .rows
        .iter()
        .map(|row| (row.value.as_str(), row.name.as_deref()))
        .collect();
    assert_eq!(
        values,
        [
            ("Deployment", Some("front")),
            (
                "PolicyException",
                Some("security/require-requests-limits-checkout-api")
            ),
            ("OPS-412", None),
        ]
    );
    assert_eq!((&text.breaking, text.notes.len()), (&None, 0));
}

#[test]
fn a_rule_is_told_by_its_group() {
    let kinds = compliance_kinds(EVERY_TOOL);
    for family in [OLD, PolicyFamily::Kyverno, PolicyFamily::Gatekeeper] {
        assert!(is_rule(&rule_key(family, "x"), &kinds), "{family:?}");
    }
    let pod = ObjectKey::namespaced(Kind::Pod, "web", "front");
    assert!(!is_rule(&pod, &kinds));
}
