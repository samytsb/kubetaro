//! The page "Compliance", a rule opened, its menu and its forms, and the popup of an order,
//! rendered headless with dioxus-ssr (X11 to X20 of `docs/behaviour.md`).
//!
//! With `KD_DIOXUS_DUMP_DIR` the pages are written, in both lights.

use dioxus::prelude::*;
use kd_api::compliance::{
    ComplianceReport, ComplianceTools, ExceptionFor, ExceptionPlace, PolicyFamily, PolicyFinding,
    PolicyMode, PolicyOrder, PolicyRule, PolicySkipped, PolicyTool, PolicyUnknown,
};
use kd_api::scans::RuleOutcome;
use kd_catalog::{Catalog, Locale};
use kd_tokens::room::Light;
use kd_ui_dioxus::compliance::order::{ExceptDialog, NewRule, PolicyDialog};
use kd_ui_dioxus::compliance::{ComplianceTab, Group, Keep, Unfolded};
use kd_ui_dioxus::fixture::compliance::{
    ORDER_REQUEST, REQUESTS, compliance_fixture, compliance_ui, facts, new_exception, order_popup,
    reading_report, report, rule_fixture, rule_ui,
};
use kd_ui_dioxus::fixture::fleet::dump_page_at;
use kd_ui_dioxus::page::APP_CSS;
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

const OLD: PolicyFamily = PolicyFamily::KyvernoOld;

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
    assert!(
        !html.contains("compliance."),
        "{name} shows the key of a text"
    );
    dump_page_at(name, &html, &catalog, window);
    html
}

/// The page `name` in French, in both lights, with plain spaces.
fn both_lights(name: &str, fixture: impl Fn() -> Fixture, ui: &UiState) -> String {
    let mut night = ui.clone();
    night.light.system = Light::Night;
    let dark = format!("{name}-night");
    render_in(&dark, fixture(), night, Locale::Fr, WINDOW);
    render_in(name, fixture(), ui.clone(), Locale::Fr, WINDOW).replace(['\u{a0}', '\u{202f}'], " ")
}

fn page(name: &str, report: &ComplianceReport, ui: &UiState) -> String {
    both_lights(name, || compliance_fixture(report.clone()), ui)
}

/// The rule `name` of the first family of Kyverno opened over the page.
fn opened(dump: &str, name: &str, change: impl FnOnce(&mut UiState)) -> String {
    let mut ui = rule_ui(OLD, name);
    change(&mut ui);
    both_lights(dump, || rule_fixture(report(), OLD, name), &ui)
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

/// The piece of `html` from `from` to the next `to`.
fn cut<'a>(html: &'a str, from: &str, to: &str) -> &'a str {
    let start = html.find(from).unwrap_or_else(|| panic!("{from}"));
    let end = html[start..].find(to).expect("its end");
    &html[start..start + end]
}

/// The page itself, without the frame around it.
fn center(html: &str) -> &str {
    cut(html, "<main", "</main>")
}

/// The detail, without the frame around it.
fn drawer(html: &str) -> &str {
    cut(html, "<aside class=\"drawer", "</aside>")
}

/// The dialog, which comes last.
fn dialog(html: &str) -> &str {
    let start = html.find("<div class=\"dialog").expect("a dialog");
    &html[start..]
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

/// No page gives a score, nor says that a cluster is safe (X12).
fn no_score(html: &str) {
    let said = text(html).to_lowercase();
    for word in [
        "sécuris",
        "sûr ",
        "sain ",
        "aucun risque",
        "score",
        "note de",
    ] {
        assert!(!said.contains(word), "{word}");
    }
    assert!(!said.contains(" %"), "a percentage");
}

/// The rules by what has to be done: what is broken, what is off, what nobody knows, what is
/// respected (X11, X12).
#[test]
fn the_rules_come_by_what_has_to_be_done() {
    let html = page("compliance-rules", &report(), &compliance_ui());
    let page = text(center(&html));
    in_order(
        &page,
        &[
            "Toutes",
            "Bloquent",
            "Avertissent",
            "Observent",
            "Nouvelle règle…",
            "Pas respectées",
            "allowed-registries",
            "require-app-label",
            "require-pod-probes",
            REQUESTS,
            "required-owner",
            "disallow-latest-tag",
            "Pas prêtes ou pas appliquées",
            "check-image-signature",
            "On ne sait pas",
            "restrict-node-port",
            "Respectées",
            "disallow-privileged",
        ],
    );
    assert!(
        page.contains("134 violations"),
        "Gatekeeper counts violations"
    );
    assert!(page.contains("8 objets"), "Kyverno counts objects");
    assert!(!page.contains("KSV-0014"), "the checks of Trivy are folded");
    no_score(&html);
    let tabs = text(cut(&html, "<div class=\"vtabs\"", "</div>"));
    assert_eq!(tabs, "Règles 12 Qui les enfreint 11");
    let sidebar = cut(&html, "<nav", "<main");
    assert!(text(sidebar).contains("Conformité"));
}

/// A mode keeps its rules, and the checks of Trivy unfold without a mode.
#[test]
fn a_mode_keeps_its_rules_and_the_checks_have_none() {
    let mut ui = compliance_ui();
    ui.compliance.keep = Keep::Mode(PolicyMode::Block);
    let blocking = text(center(&page("compliance-keep", &report(), &ui)));
    assert!(blocking.contains("allowed-registries"));
    assert!(!blocking.contains(REQUESTS));

    let mut ui = compliance_ui();
    ui.compliance.groups.insert(Group::Checks);
    ui.compliance.groups.insert(Group::Changes);
    let html = page("compliance-checks", &report(), &ui);
    let page = text(center(&html));
    in_order(&page, &["add-default-labels", "KSV-0014", "Trivy"]);
}

/// The word of a rule without a mode keeps the place of the others, which have an icon before it.
#[test]
fn a_rule_without_a_mode_keeps_the_place_of_the_icon() {
    let mut ui = compliance_ui();
    ui.compliance.groups.insert(Group::Changes);
    let html = page("compliance-changes", &report(), &ui);
    let bare = "class=\"rul-mode bare\" title=\"Modifie\"><span>Modifie</span></span>";
    assert_eq!(center(&html).matches(bare).count(), 1, "{html}");
    let observes = cut(
        center(&html),
        "class=\"rul-mode\" title=\"Observe\"",
        "<span>",
    );
    assert!(observes.contains("<svg"), "{observes}");
}

/// Who breaks them: a workload unfolded has each rule with what it says and its exception (X14).
#[test]
fn a_workload_has_its_rules_and_an_exception_for_each() {
    let mut ui = compliance_ui();
    ui.compliance.tab = ComplianceTab::Who;
    let on = Unfolded::Debtor(
        Some("orders".to_string()),
        "CronJob".to_string(),
        "nightly-export".to_string(),
    );
    ui.compliance.selected = Some(on.id());
    ui.compliance.unfolded = Some(on);
    let html = page("compliance-who", &report(), &ui);
    let page = text(center(&html));
    // A rule can be about a ConfigMap or a Node.
    in_order(
        &page,
        &[
            "11 objets enfreignent au moins une règle, dans 5 namespaces",
            "Pour chaque objet, ce qui bloque vient d'abord.",
            "Gatekeeper ne liste qu'une partie des violations de chaque règle : des objets peuvent \
             manquer.",
            "Objet",
            "checkout",
            "monitoring",
            "orders",
            "nightly-export",
            "4 règles",
        ],
    );
    let panel = text(cut(&html, "<div class=\"scn-open", "</div>"));
    in_order(
        &panel,
        &[
            "require-app-label",
            "The label app.kubernetes.io/name is missing.",
            "Exception…",
            "require-pod-probes",
            REQUESTS,
            "required-owner",
        ],
    );
    no_score(&html);
}

/// One tool only: its part, and nothing of the other; none at all: nothing to manage (X11).
#[test]
fn one_tool_has_its_part_only() {
    let mut only = report();
    only.tools = ComplianceTools {
        kyverno: true,
        reports: true,
        ..ComplianceTools::default()
    };
    only.rules
        .retain(|rule| rule.family != PolicyFamily::Gatekeeper);
    only.engines
        .retain(|engine| engine.tool == PolicyTool::Kyverno);
    only.others = Vec::new();
    let html = page("compliance-kyverno", &only, &compliance_ui());
    let page = text(center(&html));
    assert!(!page.contains("Gatekeeper"), "{page}");
    assert!(page.contains("Kyverno 1.19.2"));

    let reading = text(center(&crate::page(
        "compliance-reading",
        &reading_report(),
        &compliance_ui(),
    )));
    assert!(!reading.contains("Pas respectées"));
}

/// "Lu à" is the moment of an answer: when nothing could be read, the page was only tried.
#[test]
fn a_page_that_read_nothing_says_when_it_was_tried() {
    for (nothing_read, word, other) in [(true, "Essayé à", "Lu à"), (false, "Lu à", "Essayé à")]
    {
        let mut own = report();
        own.nothing_read = nothing_read;
        let said = text(center(&page("compliance-tried", &own, &compliance_ui())));
        assert!(said.contains(word) && !said.contains(other), "{said}");
    }
}

/// A rule opened: what it says, who breaks it, its exceptions, what it is about, who writes it
/// (X13).
/// What the engine could not check is apart, with its reason, and in no count.
#[test]
fn what_could_not_be_checked_is_not_said_to_break_the_rule() {
    let mut own = report();
    let of = |rule: &&mut PolicyRule| rule.key.name == REQUESTS;
    let rule = own.rules.iter_mut().find(of).expect("the rule");
    let mut objects = std::mem::take(&mut rule.objects);
    objects.truncate(2);
    for object in &mut objects {
        object.outcome = RuleOutcome::Error;
        object.message = "no such key: team".to_string();
    }
    rule.unchecked = objects;
    rule.finding = PolicyFinding::Unknown(PolicyUnknown::NotChecked);
    let ui = rule_ui(OLD, REQUESTS);
    let make = || rule_fixture(own.clone(), OLD, REQUESTS);
    let html = both_lights("compliance-rule-unchecked", make, &ui);
    let said = text(drawer(&html));
    in_order(
        &said,
        &[
            "On ne sait pas qui l'enfreint : son moteur n'a pas pu tout vérifier",
            "Pas vérifiés 2",
            "cache-redis",
            "no such key: team",
        ],
    );
    assert!(!said.contains("Ne la respectent pas"), "{said}");
    assert!(!said.contains("Exception…"), "{said}");
}

#[test]
fn a_rule_opened_says_who_breaks_it_and_who_is_excepted() {
    let html = opened("compliance-rule", REQUESTS, |_| {});
    let detail = text(drawer(&html));
    in_order(
        &detail,
        &[
            REQUESTS,
            "Changer le mode",
            "Faire une exception…",
            "Éditer",
            "Supprimer…",
            "8 objets ne la respectent pas",
            "cache-redis",
            "Exception…",
            "legacy-batch",
            "Retirer…",
            "Remplacé en mars, voir OPS-412",
            "Essais des équipes",
            "kube-system",
            "Argo CD",
            "policies",
        ],
    );
    no_score(&html);
}

/// The button is over the end of the row, out of a cell without any width: the cells of these
/// tables hide what goes out of them.
#[test]
fn the_button_of_a_row_is_not_cut_to_nothing() {
    let cell = cut(APP_CSS, "\n.ov-main .rul-t .act {", "}");
    assert!(cell.contains("width: 0"), "{cell}");
    assert!(cell.contains("overflow: visible"), "{cell}");
    // It hides the end of the message beside it, not the lines over and under its row.
    let button = cut(APP_CSS, "\n.ov-main .rul-t .act .btn {", "}");
    assert!(
        button.contains("box-shadow: -8px 0 0 var(--app)"),
        "{button}"
    );
}

/// A name that opens has a ring that goes out of its cell. The cell lets it out: the table is not
/// moved for it, and its lines start where the text does.
#[test]
fn the_ring_of_a_name_goes_out_of_its_cell() {
    let cell = cut(APP_CSS, "\n.rul-t th:has(> .scn-go) {", "}");
    assert!(cell.contains("overflow: visible"), "{cell}");
    assert!(!APP_CSS.contains(".rul-t { width: calc("));
}

/// The current mark is a wash with its ring inside (`row-selected` of DESIGN.md).
#[test]
fn the_current_name_has_the_mark_of_every_other() {
    let mark = cut(APP_CSS, "\n.scn-go.on {", "}");
    assert!(mark.contains("background: var(--r-row-cursor);"), "{mark}");
    let ring = "box-shadow: inset 0 0 0 1.5px var(--r-row-cursor-ring);";
    assert!(mark.contains(ring), "{mark}");
}

/// The line between two rows is the one of the second. No rule looks at the element after its own
/// (`:has(+ …)`): WebKitGTK does not look at it again when that one comes or goes away.
#[test]
fn the_last_row_of_a_section_has_no_line_to_hide() {
    for row in [
        "row", "scn-row", "tlk-row", "rgt-row", "cmp-row", "upg-row", "rsz-row", "chg-row",
        "clu-row", "pf-row", "helm-rev", "wrow", "irow",
    ] {
        let line = format!("\n.{row} + .{row}::after {{ content: \"\"; }}");
        assert!(APP_CSS.contains(&line), "{row}");
    }
    let looks_ahead = |line: &&str| line.contains(":has(+") || line.contains(":has(~");
    assert_eq!(APP_CSS.lines().find(looks_ahead), None);
}

/// What the reports left out may break the rule: it is said on its page, and before it blocks.
#[test]
fn what_an_engine_left_out_is_said_beside_what_it_respects() {
    let mut own = report();
    let of = |rule: &&mut PolicyRule| rule.key.name == REQUESTS;
    let rule = own.rules.iter_mut().find(of).expect("the rule");
    rule.objects = Vec::new();
    rule.finding = PolicyFinding::Respected { at: None };
    let left = |objects: u32, exception: Option<&str>, ended: bool| PolicySkipped {
        objects,
        exception: exception.map(str::to_string),
        ended,
    };
    rule.skipped = vec![
        left(1, Some("security/of-march"), true),
        left(2, Some("security/tests"), false),
        left(3, None, false),
    ];
    let said = [
        "Dans les rapports lus, 1 objet n'a pas été vérifié : l'exception security/of-march l'a \
         laissé de côté, alors que sa date est passée.",
        "Dans les rapports lus, 2 objets n'ont pas été vérifiés : l'exception security/tests les \
         a laissés de côté.",
        "Dans les rapports lus, 3 objets n'ont pas été vérifiés : son moteur les a laissés de \
         côté.",
    ];
    let make = || rule_fixture(own.clone(), OLD, REQUESTS);
    let html = both_lights("compliance-rule-skipped", make, &rule_ui(OLD, REQUESTS));
    let first = "Tout ce qu'elle a vérifié la respecte.";
    let page = [&[first], said.as_slice()].concat();
    in_order(&text(drawer(&html)), &page);

    let mode = PolicyMode::Block;
    let html = popup_of(
        &own,
        "compliance-block-skipped",
        PolicyOrder::SetMode { mode },
        true,
    );
    let first = "Rien de ce qu'elle a vérifié ne l'enfreint aujourd'hui.";
    let popup = [&[first], said.as_slice()].concat();
    in_order(&text(dialog(&html)), &popup);
}

/// The menu of the modes says what each one does, and which one it has.
#[test]
fn the_menu_has_the_modes_the_rule_can_take() {
    let html = opened("compliance-mode-menu", REQUESTS, |ui| {
        ui.detail.as_mut().expect("the detail").mode_menu = true;
    });
    let menu = text(cut(&html, "<div class=\"pmenu rul-pmenu", "</div>"));
    in_order(&menu, &["Bloquer…", "Observer…", "en ce moment"]);
    assert!(!menu.contains("Avertir"), "this family has two modes");
}

/// The popup of an order, over the rule.
fn popup(dump: &str, order: PolicyOrder, read: bool) -> String {
    popup_of(&report(), dump, order, read)
}

fn popup_of(report: &ComplianceReport, dump: &str, order: PolicyOrder, read: bool) -> String {
    let rule = report
        .rules
        .iter()
        .find(|rule| rule.key.name == REQUESTS)
        .expect("the rule");
    let mut own = facts(rule);
    if matches!(order, PolicyOrder::Except { .. }) {
        own.creates = Some(new_exception());
    }
    let request = order_popup(rule, order, read.then_some(own));
    let ui = popup_open(rule_ui(OLD, REQUESTS), ORDER_REQUEST);
    both_lights(
        dump,
        || {
            let mut fixture = rule_fixture(report.clone(), OLD, REQUESTS);
            fixture.data.protected.confirmation = Some(Box::new(request.clone()));
            fixture
        },
        &ui,
    )
}

/// To block: who breaks the rule now comes first, and what runs keeps running (X15).
#[test]
fn a_rule_that_will_refuse_names_what_it_would_refuse() {
    let mode = PolicyMode::Block;
    let html = popup("compliance-block", PolicyOrder::SetMode { mode }, true);
    let said = text(dialog(&html));
    in_order(
        &said,
        &[
            "ClusterPolicy",
            REQUESTS,
            "Mode",
            "Observe",
            "Bloque",
            "8 objets",
            "cache-redis",
            "debug-tools",
            "Ce qui tourne continue de tourner",
            "policies",
            "Annuler",
            "Bloquer",
        ],
    );
    let waits = popup(
        "compliance-block-reading",
        PolicyOrder::SetMode { mode },
        false,
    );
    let submit = dialog(&waits).rfind("<button").expect("its button");
    assert!(
        dialog(&waits)[submit..].contains("disabled"),
        "not read yet"
    );
}

/// An exception: the form with the object and the reason, then the popup with what it makes (X16).
#[test]
fn an_exception_is_asked_for_with_its_reason() {
    let target = ExceptionFor {
        namespace: "checkout".to_string(),
        workload: Some(("Deployment".to_string(), "checkout-api".to_string())),
    };
    let form = |from: Option<ExceptionFor>, family: PolicyFamily| {
        let report = report();
        let own = report
            .rules
            .iter()
            .find(|rule| rule.family == family && rule.key.name != "allowed-registries")
            .filter(|_| family == PolicyFamily::Gatekeeper)
            .or_else(|| report.rules.iter().find(|rule| rule.key.name == REQUESTS))
            .expect("a rule");
        ExceptDialog::new(own, from)
    };
    let show = |dump: &str, dialog: ExceptDialog| {
        opened(dump, REQUESTS, move |ui| {
            ui.protected.policy = Some(Box::new(PolicyDialog::Except(Box::new(dialog))));
        })
    };
    let html = show("compliance-except", form(Some(target.clone()), OLD));
    let said = text(dialog(&html));
    in_order(
        &said,
        &[
            "Deployment checkout-api",
            "checkout",
            "3 objets",
            "Raison",
            "Annuler",
            "Continuer…",
        ],
    );
    let submit = dialog(&html).rfind("<button").expect("its button");
    assert!(
        dialog(&html)[submit..].contains("disabled"),
        "no reason yet"
    );

    let by_hand = text(dialog(&show("compliance-except-fields", form(None, OLD))));
    in_order(&by_hand, &["Namespace", "Type", "Nom"]);
    let gatekeeper = show(
        "compliance-except-gatekeeper",
        form(None, PolicyFamily::Gatekeeper),
    );
    assert!(text(dialog(&gatekeeper)).contains("Gatekeeper"));
    assert!(!dialog(&gatekeeper).contains("<select"), "a namespace only");

    let order = PolicyOrder::Except {
        target,
        reason: "Limites posées avec la version 2.3, le 15 janvier".to_string(),
    };
    let html = popup("compliance-except-popup", order, true);
    // The names, as `kubectl` takes them, are in the letters of the code.
    for name in [
        "checkout-api",
        "security/require-requests-limits-checkout-api",
    ] {
        let code = format!("<code>{name}</code>");
        assert!(dialog(&html).contains(&code), "{code}");
    }
    let said = text(dialog(&html));
    in_order(
        &said,
        &[
            "Deployment checkout-api",
            "PolicyException security/require-requests-limits-checkout-api",
            "Limites posées avec la version 2.3, le 15 janvier",
            "Annuler",
        ],
    );
    assert!(
        !said.contains("application policies"),
        "nothing puts an object of its own back"
    );
}

/// A new rule starts from a model that observes, and its YAML opens first (X18).
#[test]
fn a_new_rule_starts_from_a_model() {
    let show = |dump: &str, family: PolicyFamily| {
        let mut ui = compliance_ui();
        ui.protected.policy = Some(Box::new(PolicyDialog::New(NewRule { family, model: 0 })));
        page(dump, &report(), &ui)
    };
    let html = show("compliance-new", PolicyFamily::Kyverno);
    let said = text(dialog(&html));
    // Each family of Kyverno the cluster serves has its models.
    in_order(
        &said,
        &[
            "Nouvelle règle",
            "policies.kyverno.io",
            "kyverno.io",
            "Gatekeeper",
            "Observe",
            "Ouvrir le YAML",
        ],
    );
    let gatekeeper = text(dialog(&show(
        "compliance-new-gatekeeper",
        PolicyFamily::Gatekeeper,
    )));
    assert_ne!(said, gatekeeper, "its template comes first");
}

/// A small window, and every language.
#[test]
fn the_page_reads_in_every_language_and_in_a_small_window() {
    for locale in Locale::ALL {
        let name = format!("compliance-{}", locale.code());
        let ui = compliance_ui();
        render_in(&name, compliance_fixture(report()), ui, locale, SMALL);
        let name = format!("compliance-rule-{}", locale.code());
        let fixture = rule_fixture(report(), OLD, REQUESTS);
        render_in(&name, fixture, rule_ui(OLD, REQUESTS), locale, SMALL);
    }
}

/// Where Kyverno takes no exception, the button says why.
#[test]
fn an_exception_that_would_do_nothing_is_not_offered() {
    let mut off = report();
    for engine in &mut off.engines {
        engine.exceptions = ExceptionPlace::Off;
        engine.exceptions_old = ExceptionPlace::Off;
    }
    let ui = rule_ui(OLD, REQUESTS);
    let html = both_lights(
        "compliance-no-exception",
        || rule_fixture(off.clone(), OLD, REQUESTS),
        &ui,
    );
    let reason = text(cut(&html, "id=\"detail-except-reason\"", "</span>"));
    assert!(reason.contains("Kyverno"), "{reason}");
    assert!(!drawer(&html).contains(">Exception…<"), "nor on a row");
    assert_eq!(ui.screen, Screen::Compliance);
}

/// What a screen reader has of `html`: its text, with nothing put between two pieces.
fn read(html: &str) -> String {
    let pieces = html.split('<');
    let pieces = pieces.map(|piece| piece.split_once('>').map_or(piece, |(_, text)| text));
    let text = pieces.collect::<String>();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A margin is no space: read aloud, "nightly-exportCronJob" is one word.
#[test]
fn the_name_of_a_rule_or_of_an_object_is_a_word_of_its_own() {
    let mut ui = compliance_ui();
    let rules = page("compliance-read", &report(), &ui);
    ui.compliance.tab = ComplianceTab::Who;
    let who = page("compliance-read-who", &report(), &ui);
    let page = [read(center(&rules)), read(center(&who))].concat();
    for words in ["Pas respectées 6", "nightly-export CronJob"] {
        assert!(page.contains(words), "{words} in {page}");
    }
    let glued = [&rules, &who].map(|html| html.matches("</b><span class=\"t\">").count());
    assert_eq!(glued, [0, 0], "no name against what follows it");
}
