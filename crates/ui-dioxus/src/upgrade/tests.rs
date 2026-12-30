use kd_api::upgrade::{GapWhy, ManifestApi};

use super::*;
use crate::fixture::upgrade::{
    UPGRADE_NOW, answer, api, calm_report, findings, kinds, manifests_answer, object, refused,
    report, sure, upgrade_ui,
};
use crate::keys::{FocusTarget, handle_key};
use crate::state::Region;

fn press_in(ui: &mut UiState, report: &UpgradeReport, key: &KeyInput) -> KeyOutcome {
    let pods = crate::fixture::screen_two_pods();
    let kinds = kinds();
    let page = page(
        &Catalog::french_utc(),
        &kinds,
        report,
        &ui.upgrade,
        UPGRADE_NOW,
    );
    ui.upgrade.shown = page
        .zip(report.answer.as_ref())
        .map(|(page, answer)| Shown {
            stops: stops(&page),
            target: answer.target,
            targets: answer.targets.clone(),
        });
    let outcome = handle_key(
        ui,
        key,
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
    ui.upgrade.shown = None;
    outcome
}

/// Presses `key` on the page of [`answer`], as the window does: its rows are there for the key.
fn press(ui: &mut UiState, key: KeyInput) -> KeyOutcome {
    press_in(ui, &report(answer()), &key)
}

fn named(name: KeyName) -> KeyInput {
    KeyInput {
        key: name,
        ..KeyInput::char("")
    }
}

fn plain(text: &str) -> String {
    text.replace(['\u{a0}', '\u{202f}'], " ")
}

fn page_of(report: &UpgradeReport, tab: UpgradeTab) -> Page {
    let ui = UpgradeUi {
        tab,
        ..UpgradeUi::default()
    };
    page(&Catalog::french_utc(), &kinds(), report, &ui, UPGRADE_NOW).expect("a page")
}

fn rows(page: &Page) -> Vec<&Row> {
    let lines = page.lines.iter();
    lines
        .filter_map(|line| match line {
            Line::Row(row) => Some(row),
            _ => None,
        })
        .collect()
}

/// The lines that are not rows, whether they say that something holds.
fn said(page: &Page) -> Vec<(bool, String)> {
    let said = |line: &Line| match line {
        Line::Said { fine, text } => Some((*fine, plain(&joined(text)))),
        _ => None,
    };
    page.lines.iter().filter_map(said).collect()
}

/// The name and the reason of the only finding `finding` in the section `tab`.
fn told(tab: UpgradeTab, finding: Finding) -> (String, String) {
    let mut one = answer();
    let empty = Findings::default();
    let own = findings(vec![finding]);
    one.versions.findings = empty.clone();
    one.drain.findings = empty.clone();
    one.webhooks.findings = empty.clone();
    match tab {
        UpgradeTab::Versions => one.versions.findings = own,
        UpgradeTab::Apis => one.apis.apis[0].findings = own,
        UpgradeTab::Webhooks => one.webhooks.findings = own,
        UpgradeTab::All | UpgradeTab::Drain => one.drain.findings = own,
    }
    let page = page_of(&report(one), tab);
    let rows = rows(&page);
    let [row] = rows.as_slice() else {
        panic!("one row, not {}", rows.len());
    };
    (plain(&joined(&row.name)), plain(&joined(&row.why)))
}

fn told_as(tab: UpgradeTab, finding: Finding, name: &str, why: &str) {
    assert_eq!(told(tab, finding), (name.to_string(), why.to_string()));
}

// ---------------------------------------------------------------- the words

#[test]
fn each_kind_of_finding_says_what_it_is_and_what_to_do() {
    use UpgradeTab::{Apis, Drain, Versions, Webhooks};
    let node = |name| object("nodes", "", name);
    told_as(
        Versions,
        sure(
            "Node",
            vec![node("new")],
            &[],
            FindingWhat::KubeletsTooNew { minor: Minor(33) },
        ),
        "new en 1.33",
        "Plus récent que la 1.32 : un kubelet n'est jamais plus récent que son API server",
    );
    told_as(
        Versions,
        sure("Node", vec![node("odd")], &[], FindingWhat::KubeletsUnknown),
        "odd",
        "La version du kubelet n'a pas pu être lue",
    );
    let flow = |name: &str| object("flowschemas.flowcontrol.apiserver.k8s.io", "", name);
    let written = |at| FindingWhat::Written {
        manager: "helm".to_string(),
        at,
    };
    told_as(
        Apis,
        sure("FlowSchema", vec![flow("a")], &[], written(None)),
        "a",
        "Écrit en v1beta3 par helm. À vérifier : il a pu changer depuis",
    );
    told_as(
        Apis,
        sure(
            "FlowSchema",
            vec![flow("a"), flow("b")],
            &[],
            written(Some(UPGRADE_NOW)),
        ),
        "2 FlowSchemas",
        "helm les a écrits en v1beta3, le dernier le 25/12. À vérifier : il a pu changer depuis",
    );
    told_as(
        Apis,
        sure("FlowSchema", vec![flow("a")], &[], FindingWhat::KindLeaves),
        "a",
        "Kubernetes 1.32 n'a plus ce type d'objet : ce qu'il fait est à remplacer avant",
    );
    let budget = |what| {
        let key = object("poddisruptionbudgets.policy", "shop", "api");
        sure("PodDisruptionBudget", vec![key], &[], what)
    };
    told_as(
        Drain,
        budget(FindingWhat::BudgetWaits {
            needs: 1,
            ready: 1,
            more: 1,
        }),
        "api",
        "Exige 1 Pod prêt, 1 pour l'instant : débloqué quand 1 Pod de plus sera prêt",
    );
    told_as(
        Drain,
        budget(FindingWhat::BudgetFailed),
        "api",
        "Kubernetes n'arrive pas à le calculer : il n'autorise l'arrêt d'aucun Pod",
    );
    told_as(
        Drain,
        budget(FindingWhat::BudgetUnread),
        "api",
        "Modifié, et Kubernetes ne l'a pas encore recalculé",
    );
    let webhook = |names: &[&str], resources: &[&str]| {
        let owned = |names: &[&str]| names.iter().map(ToString::to_string).collect::<Vec<_>>();
        let key = object(
            "validatingwebhookconfigurations.admissionregistration.k8s.io",
            "",
            "policy",
        );
        sure(
            "ValidatingWebhookConfiguration",
            vec![key],
            &[],
            FindingWhat::WebhookDown {
                names: owned(names),
                resources: owned(resources),
                service: "policy-system/webhook".to_string(),
            },
        )
    };
    // Several webhooks of a configuration have its name.
    told_as(
        Webhooks,
        webhook(&["a.example.com", "b.example.com"], &["*"]),
        "policy",
        "Refuse tout : aucun Pod prêt derrière webhook",
    );
    let resources = [
        "pods",
        "deployments",
        "jobs",
        "widgets",
        "ingresses",
        "services",
    ];
    told_as(
        Webhooks,
        webhook(&["a.example.com"], &resources),
        "a.example.com",
        "Refuse les Pods, les Deployments, les Jobs, les widgets et 2 autres : aucun Pod prêt derrière webhook",
    );
}

/// The sentence never says that the upgrade can start: only what was read, and what was not.
#[test]
fn the_sentence_follows_what_is_sure() {
    let page = page_of(&report(answer()), UpgradeTab::All);
    let lede = page.lede.as_deref().map(plain);
    assert_eq!(
        lede.as_deref(),
        Some("7 points à régler avant de passer en 1.32")
    );
    // Only things to check: nothing is said to be blocking.
    let mut to_check = answer();
    to_check.versions.findings = Findings::default();
    to_check.webhooks.findings = Findings::default();
    to_check.drain.findings.rows.retain(|row| !row.sure);
    to_check.drain.findings.sure = 0;
    to_check.apis.apis[0].findings.rows.retain(|row| !row.sure);
    to_check.apis.apis[0].findings.sure = 0;
    to_check.drain.single = ObjectList::default();
    let page = page_of(&report(to_check), UpgradeTab::All);
    assert_eq!(
        page.lede.as_deref().map(plain).as_deref(),
        Some("Rien de bloquant dans ce qui a été lu")
    );
    assert_eq!(page.sub, ["2 points à vérifier."]);
    // A tab has neither: they are about the whole.
    for tab in &UpgradeTab::ALL[1..] {
        let page = page_of(&report(answer()), *tab);
        assert_eq!((page.lede, page.sub.len()), (None, 0), "{tab:?}");
        assert!(!page.limits.is_empty(), "{tab:?}");
    }
    // Nothing was read yet, then not even the version.
    let nothing = UpgradeReport {
        reading: true,
        ..UpgradeReport::default()
    };
    let ui = UpgradeUi::default();
    let catalog = Catalog::french_utc();
    assert!(super::page(&catalog, &kinds(), &nothing, &ui, UPGRADE_NOW).is_none());
}

#[test]
fn each_gap_says_why_and_shows_where_it_belongs() {
    let why = |why, user: Option<&str>| {
        let gap = UpgradeGap {
            why,
            command: None,
            user: user.map(str::to_string),
            ..refused(UpgradeRead::Pods, "")
        };
        let report = UpgradeReport {
            gaps: vec![gap],
            ..report(answer())
        };
        let page = page_of(&report, UpgradeTab::Drain);
        let [gap] = page.gaps.as_slice() else {
            panic!("one gap");
        };
        assert_eq!(gap.what, "Pods non lus.");
        plain(&gap.why)
    };
    assert_eq!(
        why(GapWhy::Forbidden, Some("dev")),
        "Le compte dev n'en a pas le droit."
    );
    assert_eq!(
        why(GapWhy::Forbidden, None),
        "Ce compte n'en a pas le droit."
    );
    assert_eq!(
        why(GapWhy::TooMuch, None),
        "Il y en a plus que ce que l'app lit."
    );
    assert_eq!(
        why(GapWhy::Timeout, None),
        "La réponse n'est pas arrivée à temps."
    );
    assert_eq!(why(GapWhy::Unreachable, None), "Serveur injoignable.");
    assert_eq!(why(GapWhy::Failed, None), "Le cluster ne l'a pas donné.");
    // Each in its tab, all of them on the first one.
    let all = [
        (UpgradeRead::Nodes, UpgradeTab::Versions),
        (UpgradeRead::Served, UpgradeTab::Apis),
        (UpgradeRead::Calls, UpgradeTab::Apis),
        (UpgradeRead::Releases, UpgradeTab::Apis),
        (UpgradeRead::Pods, UpgradeTab::Drain),
        (UpgradeRead::Budgets, UpgradeTab::Drain),
        (UpgradeRead::Workloads, UpgradeTab::Drain),
        (UpgradeRead::Volumes, UpgradeTab::Drain),
        (UpgradeRead::Webhooks, UpgradeTab::Webhooks),
        (UpgradeRead::WebhookServices, UpgradeTab::Webhooks),
    ];
    let report = UpgradeReport {
        gaps: all
            .iter()
            .map(|(read, _)| refused(read.clone(), "x"))
            .collect(),
        ..report(answer())
    };
    let shown = |tab| page_of(&report, tab).gaps.len();
    assert_eq!(shown(UpgradeTab::All), all.len());
    for tab in &UpgradeTab::ALL[1..] {
        let own = all.iter().filter(|(_, own)| own == tab).count();
        assert_eq!(shown(*tab), own, "{tab:?}");
    }
}

/// What holds is said of what was read only.
#[test]
fn what_holds_is_not_said_of_what_was_not_read() {
    let calm = page_of(&calm_report(), UpgradeTab::All);
    assert!(said(&calm).iter().all(|(fine, _)| *fine));
    let mut blind = calm_report();
    let answer = blind.answer.as_mut().expect("an answer");
    answer.versions.kubelets = None;
    answer.apis.known = false;
    answer.drain = Default::default();
    answer.webhooks = Default::default();
    answer.releases = Default::default();
    let page = page_of(&blind, UpgradeTab::All);
    assert_eq!(said(&page), [], "nothing to say");
    // The counter is still on its way: no version of an API is said to be unused.
    let mut reading = report(super::tests::answer());
    let answer = reading.answer.as_mut().expect("an answer");
    answer.apis.reading_calls = true;
    answer.apis.apis[0].findings = Findings::default();
    let page = page_of(&reading, UpgradeTab::Apis);
    assert_eq!(
        said(&page),
        [(
            false,
            "Lecture du compteur des appels aux API dépréciées…".to_string()
        )]
    );
    assert!(!counts(&page));
}

/// Whether the end of the page speaks of the calls the API server counts.
fn counts(page: &Page) -> bool {
    page.limits.iter().any(|limit| limit.contains("comptés"))
}

/// What limits a count is said where something is counted.
#[test]
fn the_end_speaks_of_the_calls_where_they_were_counted() {
    let read = report(answer());
    for (tab, counted) in [
        (UpgradeTab::All, true),
        (UpgradeTab::Apis, true),
        (UpgradeTab::Versions, false),
        (UpgradeTab::Drain, false),
        (UpgradeTab::Webhooks, false),
    ] {
        assert_eq!(counts(&page_of(&read, tab)), counted, "{tab:?}");
    }
    let mut none = answer();
    for api in &mut none.apis.apis {
        api.served = false;
    }
    assert!(!counts(&page_of(&report(none), UpgradeTab::Apis)));
}

#[test]
fn the_releases_are_asked_for_then_say_what_was_read() {
    let asked = |page: &Page| page.lines.iter().any(|line| matches!(line, Line::Ask(_)));
    assert!(asked(&page_of(&report(answer()), UpgradeTab::Apis)));
    let mut none = answer();
    none.releases.total = Some(0);
    let page = page_of(&report(none), UpgradeTab::Apis);
    assert!(!asked(&page));
    assert!(said(&page).contains(&(true, "Aucune release Helm".to_string())));
    // Some could not be read, some were left out, and one names a version that leaves later.
    let mut partial = manifests_answer();
    partial.releases.total = Some(30);
    let read = partial.releases.read.as_mut().expect("read");
    read.failed = 2;
    let release = sure(
        "",
        vec![object("x", "shop", "web")],
        &[],
        FindingWhat::InManifest { revision: 4 },
    );
    read.apis.push(ManifestApi {
        api: api(
            "FlowSchema",
            "flowcontrol.apiserver.k8s.io/v1beta3",
            32,
            None,
        ),
        gone: false,
        findings: findings(vec![release]),
    });
    let page = page_of(&report(partial), UpgradeTab::Apis);
    let web = rows(&page).into_iter().last().expect("a row");
    assert_eq!(
        plain(&joined(&web.why)),
        "La révision 4 la nomme : une fois le cluster en 1.32, la prochaine mise à jour de la release échouera"
    );
    let said = said(&page);
    for line in [
        (
            true,
            "11 autres releases : aucune API retirée jusqu'à la 1.32",
        ),
        (false, "2 manifestes n'ont pas pu être lus"),
        (
            false,
            "14 releases ont été laissées de côté : il y en a plus que ce que l'app lit",
        ),
    ] {
        assert!(
            said.contains(&(line.0, line.1.to_string())),
            "{line:?} in {said:?}"
        );
    }
}

/// The keyboard and the scroll find a row by its key: each has its own.
#[test]
fn each_row_has_its_own_key() {
    let mut ui = UpgradeUi::default();
    let report = report(manifests_answer());
    let catalog = Catalog::french_utc();
    let page_with =
        |ui: &UpgradeUi| page(&catalog, &kinds(), &report, ui, UPGRADE_NOW).expect("a page");
    let toggles = stops(&page_with(&ui))
        .into_iter()
        .filter(|stop| stop.enter == Enter::Toggle)
        .map(|stop| stop.id);
    ui.unfolded = toggles.collect();
    assert_eq!(ui.unfolded.len(), 3);
    let stops = stops(&page_with(&ui));
    let keys: BTreeSet<&str> = stops.iter().map(|stop| stop.id.as_str()).collect();
    assert_eq!(keys.len(), stops.len());
}

#[test]
fn a_tab_counts_what_is_sure_and_what_is_to_check() {
    let count = |answer: &UpgradeAnswer| UpgradeTab::ALL.map(|tab| tab.count(answer));
    assert_eq!(count(&answer()), [9, 1, 2, 5, 1]);
    assert_eq!(count(&manifests_answer()), [11, 1, 4, 5, 1]);
}

// ---------------------------------------------------------------- what is asked

#[test]
fn the_host_is_asked_while_the_page_is_open() {
    let mut ui = upgrade_ui();
    let asked = query(&ui);
    assert_eq!(asked, Some(None), "the next version");
    let (command, sent) = subscription(None, 3, asked).expect("a question");
    assert_eq!(command, Command::AskUpgrade { target: None });
    let sent = sent.expect("in force");
    assert_eq!(subscription(Some(&sent), 3, asked), None, "once");
    // Another context, another target.
    assert!(subscription(Some(&sent), 4, asked).is_some());
    set_target(&mut ui, Minor(33));
    let (command, _) = subscription(Some(&sent), 3, query(&ui)).expect("a question");
    let target = Some(Minor(33));
    assert_eq!(command, Command::AskUpgrade { target });
    // Left: what is read for it stops, once.
    ui.screen = Screen::Pods;
    let left = subscription(Some(&sent), 3, query(&ui));
    assert_eq!(left, Some((Command::LeaveUpgrade, None)));
    assert_eq!(subscription(None, 3, query(&ui)), None);
}

// ---------------------------------------------------------------- the keys

#[test]
fn the_keys_move_unfold_and_open() {
    let mut ui = upgrade_ui();
    let moved = press(&mut ui, KeyInput::char("j"));
    let client = ui.upgrade.selected.clone().expect("a row");
    assert_eq!(moved.effects, [Effect::RevealIssue(client)]);
    // The client of an API has no object: Enter does nothing.
    assert!(press(&mut ui, named(KeyName::Enter)).effects.is_empty());
    assert!(ui.detail.is_none());
    press(&mut ui, named(KeyName::Home));
    press(&mut ui, named(KeyName::ArrowRight));
    assert_eq!(ui.upgrade.unfolded.len(), 1, "the two Nodes");
    press(&mut ui, named(KeyName::ArrowDown));
    let node = ui.upgrade.selected.clone().expect("a row");
    assert!(node.ends_with("/worker-1"), "{node}");
    // ← on an object folds its row, which is then the current one.
    let folded = press(&mut ui, named(KeyName::ArrowLeft));
    assert!(ui.upgrade.unfolded.is_empty());
    let parent = ui.upgrade.selected.clone().expect("a row");
    assert_eq!(folded.effects, [Effect::RevealIssue(parent)]);
    press(&mut ui, named(KeyName::Enter));
    press(&mut ui, KeyInput::char("j"));
    press(&mut ui, named(KeyName::Enter));
    let detail = ui.detail.as_ref().expect("the detail of the Node");
    assert_eq!(detail.key, object("nodes", "", "worker-1"));
    // ⌘[ comes back to the page as it was.
    crate::keys::go_back(&mut ui);
    assert_eq!((ui.screen, ui.focus), (Screen::Upgrade, Region::Table));
    assert_eq!(ui.upgrade.unfolded.len(), 1);
    press(&mut ui, named(KeyName::End));
    let last = ui.upgrade.selected.clone().expect("a row");
    assert!(last.contains("webhook"), "{last}");
}

#[test]
fn the_keys_change_the_tab_and_the_target_and_read_and_copy() {
    let mut ui = upgrade_ui();
    let picked = press(&mut ui, KeyInput::char("4"));
    assert_eq!(ui.upgrade.tab, UpgradeTab::Drain);
    // No ring is left on the tab that was clicked before.
    assert_eq!(picked.effects, [Effect::Focus(FocusTarget::Table)]);
    press(&mut ui, KeyInput::char("6"));
    assert_eq!(ui.upgrade.tab, UpgradeTab::Drain, "five tabs");
    // The digits work from the sidebar too, as on the other pages.
    ui.focus = Region::Sidebar;
    press(&mut ui, KeyInput::char("1"));
    assert_eq!(ui.upgrade.tab, UpgradeTab::All);
    ui.focus = Region::Table;
    let picked = press(&mut ui, KeyInput::char("p"));
    assert_eq!(ui.upgrade.target, Some(Minor(33)));
    assert_eq!(picked.effects, [Effect::Focus(FocusTarget::Table)]);
    let mut last = answer();
    last.target = Minor(34);
    press_in(&mut ui, &report(last), &KeyInput::char("p"));
    assert_eq!(ui.upgrade.target, Some(Minor(32)), "around");
    assert_eq!(
        press(&mut ui, KeyInput::char("r")).effects,
        send(Command::RefreshUpgrade)
    );
    assert_eq!(
        press(&mut ui, KeyInput::char("y")).effects,
        [Effect::CopyUpgrade]
    );
    // Before the first answer, there is nothing to copy; reading again still works.
    let nothing = UpgradeReport::default();
    let y = press_in(&mut ui, &nothing, &KeyInput::char("y"));
    assert!(!y.handled);
    assert!(press_in(&mut ui, &nothing, &KeyInput::char("r")).handled);
}

/// The page has no entry in the sidebar: the cursor goes to the one of the Nodes.
#[test]
fn opening_the_page_lights_the_nodes() {
    let mut ui = UiState::default();
    open(&mut ui);
    let nodes = Screen::Kind(crate::overview::kinds::nodes());
    assert_eq!(ui.screen, Screen::Upgrade);
    assert_eq!(ui.sidebar_cursor, nodes);
    assert_eq!(ui.focus, Region::Table);
    set_target(&mut ui, Minor(33));
    ui.reset_for_new_context();
    assert_eq!(ui.upgrade, UpgradeUi::default());
}

// ---------------------------------------------------------------- the copy

#[test]
fn the_markdown_has_the_whole_page_whatever_the_tab() {
    let copied = |report: &UpgradeReport| {
        let catalog = Catalog::french_utc();
        let text = markdown(&catalog, &kinds(), report, Some("prod_eu"), UPGRADE_NOW);
        plain(&text.expect("a page"))
    };
    let text = copied(&report(answer()));
    let lines: Vec<&str> = text.lines().collect();
    for line in [
        "# Avant une mise à jour",
        "**prod\\_eu**, de 1.31 à 1.32\\",
        "Lu le 25/12 14:06. API server en v1.31.4-eks-7f9249a.",
        "**7 points à régler avant de passer en 1.32.** 2 autres à vérifier. 19 workloads s'arrêteront un moment pendant le drain de leur Node.",
        "## Versions",
        "- Kubelets 1.28 (2 Nodes), 1.30 (9 Nodes), 1.31 (12 Nodes)",
        "- [ ] **2 Nodes en 1.28** (Node) À mettre à jour avant l'API server : une 1.32 accepte les kubelets depuis la 1.29",
        "  - `worker-1`, `worker-2`",
        "**FlowSchema** `flowcontrol.apiserver.k8s.io/v1beta3` devient `flowcontrol.apiserver.k8s.io/v1` servie depuis la 1.29",
        "- [ ] _À vérifier_ **argocd-flow** (Trace dans l'objet) **argocd-controller** l'a écrit en v1beta3 le 12/12. À vérifier : il a pu changer depuis",
        "- [x] **PriorityLevelConfiguration** en v1beta3 : servie, sans trace d'utilisation",
        "- [ ] **checkout** (PodDisruptionBudget, checkout, worker-1, worker-2, worker-4) Exige 3 Pods prêts, 2 pour l'instant : débloqué quand 2 Pods de plus seront prêts",
        "## Ce que cette page ne vérifie pas",
    ] {
        assert!(lines.contains(&line), "{line:?} missing in\n{text}");
    }
    assert!(text.contains("  - `tools/tool-0`, `tools/tool-1`"));
    assert!(text.contains("et 212 de plus"));
    assert!(!text.contains("\n\n\n") && text.ends_with(".\n"), "{text}");
    // What was not read is there, with its command.
    let text = copied(&calm_report());
    assert!(text.contains(
        "- **Appels aux API dépréciées non lus.** Le compte kind-admin n'a pas le droit de lire les métriques de l'API server. `kubectl auth can-i get /metrics`"
    ), "{text}");
}

/// A name of the cluster is a name in the copy, whatever it holds.
#[test]
fn a_name_of_the_cluster_is_never_markup_in_the_copy() {
    let mut hostile = answer();
    hostile.drain.findings.rows[0].about.objects[0].name = "a**b**[x](http://x)\n# y".to_string();
    let text = markdown(
        &Catalog::french_utc(),
        &kinds(),
        &report(hostile),
        Some("a`b`"),
        UPGRADE_NOW,
    )
    .expect("a page");
    assert!(!text.contains("[x](http"), "{text}");
    assert!(!text.contains("\n# y"), "{text}");
}
