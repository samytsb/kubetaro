use kd_api::view::NamespaceFilter;

use super::*;
use crate::fixture::access::{
    access_ui, account_answer, account_query, account_report, account_ui, held, holder,
    incomplete_report, kinds, refused, report, right, source, who_answer, who_query, who_report,
};
use crate::keys::{FocusTarget, go_back, handle_key};
use crate::state::Region;

/// Presses `key` on the page, as the window does: its rows are there for the key.
fn press(ui: &mut UiState, report: &AccessReport, key: KeyInput) -> KeyOutcome {
    let pods = crate::fixture::screen_two_pods();
    let kinds = kinds();
    let shown = shown(Some(report), ui.access.tab)
        .and_then(|report| page(&Catalog::french_utc(), &kinds, report, &ui.access));
    ui.access.stops = shown.map(|page| stops(&page)).unwrap_or_default();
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
    ui.access.stops = Vec::new();
    outcome
}

fn named(name: KeyName) -> KeyInput {
    KeyInput {
        key: name,
        ..KeyInput::char("")
    }
}

/// The page of `report` in French, with plain spaces in its sentence.
fn french(report: &AccessReport, ui: &AccessUi) -> Page {
    let mut page = page(&Catalog::french_utc(), &kinds(), report, ui).expect("an answer");
    page.lede = page.lede.replace('\u{a0}', " ");
    page
}

/// The sentence of an answer to `question` about `namespaces`.
fn lede(answer: WhoAnswer, question: AccessQuestion, namespaces: &[&str]) -> String {
    let query = AccessQuery::Who {
        question,
        namespaces: namespaces.iter().map(|name| (*name).to_string()).collect(),
    };
    let report = report(query, AccessAnswer::Who(answer));
    french(&report, &AccessUi::default()).lede
}

/// The sentence of `payments/api` with `rows`.
fn account_lede(rows: Vec<RightRow>, incomplete: bool) -> String {
    let answer = AccountAnswer {
        total: rows.len(),
        rows,
        ..AccountAnswer::default()
    };
    let mut report = report(account_query(), AccessAnswer::Account(answer));
    if incomplete {
        report.gaps = vec![refused(RbacList::RoleBindings, "kind-admin", &[])];
    }
    french(&report, &account_ui().access).lede
}

fn of(account: Account) -> HolderList {
    HolderList {
        total: 1,
        rows: vec![holder(
            account,
            &[held("secrets", &["get"])],
            "",
            &[],
            &[source("all", "all")],
        )],
    }
}

// ---------------------------------------------------------------- what a text names

#[test]
fn a_text_names_a_resource_as_kubectl_reads_it() {
    let kinds = kinds();
    let resource = |group: &str, resource: &str, namespaced: bool| AccessTarget::Resource {
        group: group.to_string(),
        resource: resource.to_string(),
        namespaced,
    };
    for (text, on, known) in [
        (
            "ingresses",
            resource("networking.k8s.io", "ingresses", true),
            true,
        ),
        (
            "Ingress",
            resource("networking.k8s.io", "ingresses", true),
            true,
        ),
        (
            " deployments.apps ",
            resource("apps", "deployments", true),
            true,
        ),
        (
            "deployments/scale",
            resource("apps", "deployments/scale", true),
            true,
        ),
        ("pods/exec", resource("", "pods/exec", true), true),
        ("nodes", resource("", "nodes", false), true),
        ("*", resource("*", "*", true), false),
        ("*.apps", resource("apps", "*", true), false),
        (
            "widgets.example.com",
            resource("example.com", "widgets", true),
            false,
        ),
        // Another group than the one the cluster serves is another resource.
        (
            "deployments.example.com",
            resource("example.com", "deployments", true),
            false,
        ),
        ("/metrics", AccessTarget::Url("/metrics".to_string()), false),
    ] {
        let named = resolve(text, &kinds);
        assert_eq!(named.on, on, "{text}");
        assert_eq!(named.kind.is_some(), known, "{text}");
    }
    for (text, unknown) in [
        ("widgets.example.com", true),
        ("widgets", true),
        ("pods/exec", false),
        ("*", false),
        ("/metrics", false),
    ] {
        assert_eq!(resolve(text, &kinds).is_unknown(), unknown, "{text}");
    }
}

/// Two groups with the same resource: the core one wins, as in kubectl.
#[test]
fn the_core_group_comes_first() {
    let mut kinds = kinds();
    let mut events = kinds.kinds[0].clone();
    events.plural = "events".to_string();
    events.name = "Event".to_string();
    events.group = "events.k8s.io".to_string();
    events.id = ResourceId::of("events.k8s.io", "events");
    let mut core = events.clone();
    core.group = String::new();
    core.id = ResourceId::of("", "events");
    kinds.kinds.extend([events, core]);
    assert_eq!(
        resolve("events", &kinds).kind,
        Some(ResourceId::of("", "events"))
    );
    assert_eq!(
        resolve("events.events.k8s.io", &kinds).kind,
        Some(ResourceId::of("events.k8s.io", "events"))
    );
}

// ---------------------------------------------------------------- what the page asks

#[test]
fn the_page_asks_only_while_it_is_the_screen() {
    let kinds = kinds();
    let you = AccessYou {
        account: Account::user("kind-admin"),
        groups: vec!["ops".to_string()],
    };
    let mut ui = access_ui();
    assert_eq!(
        query(&ui, &kinds, Some(&you)),
        Some(who_query(AccessQuestion::ReadSecrets))
    );
    ui.access.asked = Asked::Other;
    ui.access.verb = "delete".to_string();
    ui.access.resource = "nodes".to_string();
    assert_eq!(
        query(&ui, &kinds, None),
        Some(who_query(AccessQuestion::Other(AccessRight {
            verb: "delete".to_string(),
            on: resolve("nodes", &kinds).on,
        })))
    );
    ui.screen = Screen::Overview;
    assert_eq!(query(&ui, &kinds, Some(&you)), None);

    // The second tab: the user of the app until an account is picked.
    let mut ui = account_ui();
    assert_eq!(query(&ui, &kinds, Some(&you)), Some(account_query()));
    ui.access.account = None;
    assert_eq!(
        query(&ui, &kinds, Some(&you)),
        Some(AccessQuery::Account {
            account: you.account.clone(),
            groups: you.groups.clone(),
        })
    );
    // Not known yet: the reading says who it is.
    assert_eq!(
        query(&ui, &kinds, None),
        Some(who_query(AccessQuestion::ReadSecrets))
    );
}

#[test]
fn a_question_is_sent_once_and_leaving_stops_the_reading() {
    let secrets = who_query(AccessQuestion::ReadSecrets);
    let (command, sent) = subscription(None, 1, Some(secrets.clone())).expect("the first question");
    assert!(matches!(command, Command::AskAccess { query } if query == secrets));
    assert_eq!(sent, Some((1, secrets.clone())));
    assert!(subscription(sent.as_ref(), 1, Some(secrets.clone())).is_none());

    // Another question, and the same one on another context.
    let (_, other) = subscription(sent.as_ref(), 1, Some(account_query())).expect("another one");
    assert_eq!(other, Some((1, account_query())));
    let (_, context) = subscription(sent.as_ref(), 2, Some(secrets.clone())).expect("a context");
    assert_eq!(context, Some((2, secrets)));

    let (command, left) = subscription(sent.as_ref(), 1, None).expect("the page is left");
    assert!(matches!(command, Command::LeaveAccess));
    assert_eq!(left, None);
    assert!(subscription(None, 1, None).is_none());
}

#[test]
fn a_tab_shows_an_answer_to_its_own_question() {
    let (who, account) = (who_report(), account_report());
    assert!(shown(Some(&who), AccessTab::Who).is_some());
    assert!(shown(Some(&who), AccessTab::Account).is_none());
    assert!(shown(Some(&account), AccessTab::Account).is_some());
    assert!(shown(Some(&account), AccessTab::Who).is_none());
    assert!(shown(None, AccessTab::Who).is_none());
}

/// The API server did not say who the user is: an account has to be picked.
#[test]
fn the_second_tab_asks_for_an_account_when_the_user_is_not_known() {
    let mut ui = account_ui().access;
    ui.account = None;
    let known = who_report();
    let unknown = AccessReport {
        you: None,
        ..who_report()
    };
    assert!(must_choose(Some(&unknown), &ui));
    assert!(!must_choose(Some(&known), &ui));
    assert!(!must_choose(None, &ui));
    let reading = AccessReport {
        reading: true,
        ..unknown.clone()
    };
    assert!(!must_choose(Some(&reading), &ui));
    ui.account = Some(Account::group("sre"));
    assert!(!must_choose(Some(&unknown), &ui));
    ui.account = None;
    ui.tab = AccessTab::Who;
    assert!(!must_choose(Some(&unknown), &ui));
}

// ---------------------------------------------------------------- the sentences

#[test]
fn the_sentence_counts_who_has_the_right() {
    let secrets = || AccessQuestion::ReadSecrets;
    assert_eq!(
        lede(who_answer(), secrets(), &["payments"]),
        "4 personnes ou groupes et 3 ServiceAccounts peuvent lire les Secrets de payments"
    );
    assert_eq!(
        lede(who_answer(), secrets(), &[]),
        "4 personnes ou groupes et 3 ServiceAccounts peuvent lire les Secrets d'au moins un namespace"
    );
    assert_eq!(
        lede(who_answer(), AccessQuestion::OpenShell, &["a", "b"]),
        "4 personnes ou groupes et 3 ServiceAccounts peuvent ouvrir un shell dans au moins un des 2 namespaces choisis"
    );
    let one = |people, service_accounts| WhoAnswer {
        people,
        service_accounts,
        ..WhoAnswer::default()
    };
    assert_eq!(
        lede(
            one(of(Account::user("alice")), HolderList::default()),
            secrets(),
            &["payments"]
        ),
        "1 personne ou groupe peut lire les Secrets de payments"
    );
    assert_eq!(
        lede(
            one(
                HolderList::default(),
                of(Account::service_account("payments", "api"))
            ),
            secrets(),
            &["payments"]
        ),
        "1 ServiceAccount peut lire les Secrets de payments"
    );
}

/// A right given to everybody is not "1 group".
#[test]
fn the_sentence_says_everybody_and_anybody() {
    let given_to = |account| WhoAnswer {
        people: of(account),
        ..who_answer()
    };
    for (account, who) in [
        (Account::group(GROUP_AUTHENTICATED), "Tout compte connecté"),
        (
            Account::group(GROUP_UNAUTHENTICATED),
            "N'importe qui, même sans compte,",
        ),
        (
            Account::user(USER_ANONYMOUS),
            "N'importe qui, même sans compte,",
        ),
    ] {
        assert_eq!(
            lede(
                given_to(account),
                AccessQuestion::ReadSecrets,
                &["payments"]
            ),
            format!("{who} peut lire les Secrets de payments")
        );
    }
    // Some of the Secrets only: it is one row among the others.
    let mut some = given_to(Account::group(GROUP_AUTHENTICATED));
    some.people.rows[0].names = vec!["public".to_string()];
    assert_eq!(
        lede(some, AccessQuestion::ReadSecrets, &["payments"]),
        "1 personne ou groupe et 3 ServiceAccounts peuvent lire les Secrets de payments"
    );
}

/// "Nobody" is said only when everything was read and nothing else reaches it.
#[test]
fn nobody_is_never_said_too_soon() {
    let ask = |answer| lede(answer, AccessQuestion::ReadSecrets, &["payments"]);
    assert_eq!(
        ask(WhoAnswer::default()),
        "Personne ne peut lire les Secrets de payments"
    );
    assert_eq!(
        ask(WhoAnswer {
            by_pod: who_answer().by_pod,
            ..WhoAnswer::default()
        }),
        "Personne ne peut lire les Secrets de payments directement"
    );
    assert_eq!(
        ask(WhoAnswer {
            by_pod: who_answer().by_pod,
            kubernetes: who_answer().kubernetes,
            ..WhoAnswer::default()
        }),
        "Seuls des comptes de Kubernetes peuvent lire les Secrets de payments"
    );
    let mut missing = report(
        who_query(AccessQuestion::ReadSecrets),
        AccessAnswer::Who(WhoAnswer::default()),
    );
    missing.gaps = vec![refused(RbacList::Roles, "kind-admin", &[])];
    assert_eq!(
        french(&missing, &AccessUi::default()).lede,
        "Aucun compte trouvé qui peut lire les Secrets de payments, mais la réponse est incomplète"
    );
    assert!(
        french(&incomplete_report(), &AccessUi::default())
            .lede
            .starts_with("Au moins ")
    );
}

#[test]
fn the_free_question_is_a_sentence_for_every_verb() {
    let kinds = kinds();
    let ask = |verb: &str, resource: &str| {
        let right = AccessRight {
            verb: verb.to_string(),
            on: resolve(resource, &kinds).on,
        };
        lede(
            WhoAnswer::default(),
            AccessQuestion::Other(right),
            &["payments"],
        )
    };
    for (verb, resource, said) in [
        ("create", "pods", "créer des Pods dans payments"),
        ("get", "configmaps", "lire des ConfigMaps dans payments"),
        (
            "deletecollection",
            "jobs",
            "supprimer des Jobs en bloc dans payments",
        ),
        // Neither a Node nor a URL is in a namespace.
        ("delete", "nodes", "supprimer des Nodes"),
        ("get", "/metrics", "lire /metrics"),
        ("*", "secrets", "tout faire sur des Secrets dans payments"),
        (
            "use",
            "widgets.example.com",
            "utiliser le verbe use sur widgets dans payments",
        ),
    ] {
        assert_eq!(ask(verb, resource), format!("Personne ne peut {said}"));
    }
}

#[test]
fn the_sentence_of_an_account_says_its_sensitive_rights() {
    let sensitive = |own: SensitiveRight, namespace: &str| {
        right(
            RightGroup::Sensitive(own),
            &[held("secrets", &["get"])],
            namespace,
            &[],
            &[source("a", "a")],
        )
    };
    let read = right(
        RightGroup::Read,
        &[held("pods", &["get"])],
        "payments",
        &[],
        &[source("a", "a")],
    );
    assert_eq!(
        french(&account_report(), &account_ui().access).lede,
        "Dans payments, api peut lire 2 Secrets, ouvrir un shell dans les Pods et créer des Pods"
    );
    for (rows, incomplete, said) in [
        (
            vec![sensitive(SensitiveRight::ReadSecrets, "")],
            false,
            "Dans tous les namespaces, api peut lire les Secrets",
        ),
        (
            vec![
                sensitive(SensitiveRight::ReadSecrets, ""),
                sensitive(SensitiveRight::OpenShell, "payments"),
            ],
            false,
            "Selon le namespace, api peut lire les Secrets et ouvrir un shell dans les Pods",
        ),
        // Everything holds the rest.
        (
            vec![
                sensitive(SensitiveRight::Everything, "payments"),
                sensitive(SensitiveRight::ReadSecrets, "payments"),
            ],
            false,
            "Dans payments, api peut tout faire",
        ),
        (
            vec![
                sensitive(SensitiveRight::ReadSecrets, "payments"),
                sensitive(SensitiveRight::OpenShell, "payments"),
                sensitive(SensitiveRight::CreatePods, "payments"),
                sensitive(SensitiveRight::ChangeRights, "payments"),
                sensitive(SensitiveRight::CreateTokens, "payments"),
            ],
            false,
            "Dans payments, api peut lire les Secrets, ouvrir un shell dans les Pods, créer des Pods et 2 autres",
        ),
        (vec![read.clone()], false, "api n'a aucun droit sensible"),
        (Vec::new(), false, "api n'a aucun droit en propre"),
        (
            vec![read],
            true,
            "Aucun droit sensible trouvé pour api, mais la réponse est incomplète",
        ),
        (
            Vec::new(),
            true,
            "Aucun droit sensible trouvé pour api, mais la réponse est incomplète",
        ),
    ] {
        assert_eq!(account_lede(rows, incomplete), said);
    }
    let unlimited = AccountAnswer {
        unlimited: true,
        ..account_answer()
    };
    assert_eq!(
        french(
            &report(account_query(), AccessAnswer::Account(unlimited)),
            &account_ui().access
        )
        .lede,
        "api peut tout faire : le RBAC ne limite pas le groupe system:masters"
    );
}

/// The rows of the rights of `payments/api`, out of any other row.
fn right_rows(rows: Vec<RightRow>, ui: &UiState) -> Vec<Row> {
    let answer = AccountAnswer {
        total: rows.len(),
        rows,
        ..AccountAnswer::default()
    };
    let report = report(account_query(), AccessAnswer::Account(answer));
    let lines = french(&report, &ui.access).lines.into_iter();
    lines
        .filter_map(|line| match line {
            Line::Row(row) if row.parent.is_none() => Some(*row),
            _ => None,
        })
        .collect()
}

#[test]
fn a_right_to_create_pods_counts_the_ways_it_does_not_name() {
    let said = |resources: &[&str]| {
        let held: Vec<Held> = resources
            .iter()
            .map(|resource| held(resource, &["create"]))
            .collect();
        let group = RightGroup::Sensitive(SensitiveRight::CreatePods);
        let row = right(group, &held, "payments", &[], &[source("all", "all")]);
        joined(&right_rows(vec![row], &account_ui())[0].name)
    };
    let mut ways = vec![
        "deployments.apps",
        "statefulsets.apps",
        "daemonsets.apps",
        "jobs.batch",
    ];
    assert_eq!(
        said(&ways),
        "Créer des Pods avec des Deployments, StatefulSets, DaemonSets et Jobs"
    );
    ways.push("cronjobs.batch");
    assert_eq!(
        said(&ways),
        "Créer des Pods avec des Deployments, StatefulSets, DaemonSets, Jobs et 1 autre"
    );
}

/// The roles are read again: the right the user unfolded is the one that stays unfolded.
#[test]
fn a_right_keeps_its_row_when_another_comes_before_it() {
    let mut rows = account_answer().rows;
    let mut ui = account_ui();
    let nodes = right_rows(rows.clone(), &ui).pop().expect("the Nodes");
    ui.access.unfolded = [nodes.id.clone()].into();
    let more = right(
        RightGroup::Delete,
        &[held("pods", &["delete"])],
        "payments",
        &[],
        &[source("payments/api-pods", "payments/api-pods")],
    );
    rows.insert(3, more);
    let open: Vec<String> = right_rows(rows, &ui)
        .iter()
        .filter(|row| row.open == Some(true))
        .map(|row| joined(&row.name))
        .collect();
    assert_eq!(open, ["Nodes"]);
}

/// The same role in one more namespace is still one row (Q4).
#[test]
fn a_right_given_in_one_more_namespace_keeps_its_row() {
    let row = |namespaces: &[&str]| RightRow {
        place: AccessPlace::Namespaces(namespaces.iter().map(ToString::to_string).collect()),
        ..account_answer().rows.pop().expect("a right")
    };
    let id = |namespaces: &[&str]| right_id("rgt-right", &row(namespaces));
    assert_eq!(id(&["payments", "shop"]), id(&["shop"]));
}

/// One row is what one role gives with the same verbs (Q4): two of them can be about the same
/// resources in the same place.
#[test]
fn no_two_rights_share_a_row() {
    let row = |verbs: &[&str], namespace: &str, names: &[&str], role: &str| {
        let held = [held("deployments.apps", verbs)];
        let binding = [source("payments/api", role)];
        right(RightGroup::Read, &held, namespace, names, &binding)
    };
    let other_group = RightRow {
        held: vec![held("deployments.example.com", &["get"])],
        ..row(&["get"], "payments", &[], "view")
    };
    let rows = vec![
        row(&["get"], "payments", &[], "view"),
        row(&["get", "list"], "payments", &[], "view"),
        row(&["get"], "payments", &["api"], "view"),
        row(&["get"], "payments", &[], "payments/view"),
        row(&["get"], "", &[], "view"),
        other_group,
    ];
    let ids: BTreeSet<String> = right_rows(rows.clone(), &account_ui())
        .into_iter()
        .map(|row| row.id)
        .collect();
    assert_eq!(ids.len(), rows.len(), "{ids:?}");
}

/// What was read in the namespaces the question is about misses nothing.
#[test]
fn a_list_read_in_the_picked_namespaces_is_not_missing() {
    let ask = |namespaces: &[&str], gap| {
        let mut report = report(
            AccessQuery::Who {
                question: AccessQuestion::ReadSecrets,
                namespaces: namespaces.iter().map(|name| (*name).to_string()).collect(),
            },
            AccessAnswer::Who(who_answer()),
        );
        report.gaps = vec![gap];
        french(&report, &AccessUi::default()).gaps
    };
    let read_in = |list| refused(list, "bob", &["payments"]);
    assert!(ask(&["payments"], read_in(RbacList::RoleBindings)).is_empty());
    assert_eq!(
        ask(&["payments", "shop"], read_in(RbacList::RoleBindings)).len(),
        1
    );
    // Every namespace is asked for, or the list is one of the whole cluster.
    assert_eq!(ask(&[], read_in(RbacList::RoleBindings)).len(), 1);
    let gaps = ask(&["payments"], read_in(RbacList::ClusterRoleBindings));
    assert_eq!(gaps.len(), 1);
    assert_eq!(
        gaps[0].command.as_deref(),
        Some(
            "kubectl auth can-i list clusterrolebindings.rbac.authorization.k8s.io --all-namespaces"
        )
    );
}

// ---------------------------------------------------------------- the popovers

fn labels(ui: &AccessUi, field: Field, query: &str, report: &AccessReport) -> Vec<String> {
    let menu = AccessMenu {
        field,
        query: query.to_string(),
        cursor: 0,
    };
    choices(&Catalog::french_utc(), &menu, ui, Some(report), &kinds())
        .into_iter()
        .map(|choice| {
            let hint = choice
                .hint
                .map(|hint| format!(" ({hint})"))
                .unwrap_or_default();
            let mark = if choice.checked { "✓" } else { "" };
            format!("{mark}{}{hint}", choice.label)
        })
        .collect()
}

#[test]
fn an_account_is_found_or_written() {
    let ui = account_ui().access;
    let report = account_report();
    let all = labels(&ui, Field::Account, "", &report);
    assert_eq!(all[0], "Vous (kind-admin)");
    assert!(all.contains(&"✓payments / api (ServiceAccount)".to_string()));
    assert_eq!(all.len(), 10);
    assert_eq!(
        labels(&ui, Field::Account, "payments/ci", &report),
        [
            "payments / ci (ServiceAccount)",
            "payments/ci (Utilisateur)",
            "payments/ci (Groupe)",
        ]
    );
    // One the bindings do not name: it may have the rights of everybody.
    assert_eq!(
        labels(&ui, Field::Account, "shop/web", &report),
        [
            "shop / web (ServiceAccount)",
            "shop/web (Utilisateur)",
            "shop/web (Groupe)",
        ]
    );
    // The user name of a ServiceAccount is that ServiceAccount.
    assert_eq!(
        labels(
            &ui,
            Field::Account,
            "system:serviceaccount:shop:web",
            &report
        )[0],
        "shop / web (ServiceAccount)"
    );
}

#[test]
fn groups_verbs_and_resources_are_found_or_written() {
    let report = account_report();
    let mut ui = access_ui().access;
    ui.groups = vec!["ops".to_string()];
    // Everybody is in it already.
    assert_eq!(
        labels(&ui, Field::Groups, "", &report),
        ["✓ops", "payments-devs", "sre"]
    );
    assert_eq!(labels(&ui, Field::Groups, "admins", &report), ["admins"]);
    assert_eq!(labels(&ui, Field::Groups, "ops", &report), ["✓ops"]);

    ui.verb = "get".to_string();
    assert_eq!(labels(&ui, Field::Verb, "", &report).len(), VERBS.len());
    assert_eq!(labels(&ui, Field::Verb, "get", &report), ["✓get"]);
    assert_eq!(labels(&ui, Field::Verb, "Mount", &report), ["mount"]);
    assert!(labels(&ui, Field::Verb, "read all", &report).is_empty());

    ui.resource = "deployments.apps".to_string();
    assert_eq!(
        labels(&ui, Field::Resource, "deploy", &report),
        ["✓deployments (apps)", "deployments/scale", "deploy"]
    );
    assert_eq!(
        labels(&ui, Field::Resource, "Deployment", &report),
        ["✓deployments (apps)", "deployments/scale"]
    );
    assert_eq!(
        labels(&ui, Field::Resource, "/healthz", &report),
        ["/healthz"]
    );
    // Those that start as the text come first.
    assert_eq!(
        labels(&ui, Field::Resource, "roles", &report)[..2],
        [
            "roles (rbac.authorization.k8s.io)",
            "clusterroles (rbac.authorization.k8s.io)"
        ]
    );
}

#[test]
fn the_popover_keeps_the_keys_and_picks_with_enter() {
    let report = who_report();
    let mut ui = access_ui();
    ui.access.selected = Some("rgt-people-Group-/sre".to_string());
    // "/" is the free question, on its resource.
    assert!(press(&mut ui, &report, KeyInput::char("/")).handled);
    assert_eq!(ui.access.asked, Asked::Other);
    assert_eq!(
        ui.access.menu.as_ref().map(|menu| menu.field),
        Some(Field::Resource)
    );
    set_menu_query(&mut ui, "deploy".to_string());
    let rows = |ui: &UiState| {
        let menu = ui.access.menu.as_ref().expect("the popover");
        choices(
            &Catalog::french_utc(),
            menu,
            &ui.access,
            Some(&report),
            &kinds(),
        )
    };
    let found = rows(&ui);
    let down = menu_key(&mut ui, &named(KeyName::ArrowDown), &found);
    assert_eq!(down.effects, [Effect::RevealNamespaceRow(1)]);
    menu_key(&mut ui, &named(KeyName::ArrowUp), &found);
    menu_key(&mut ui, &named(KeyName::ArrowUp), &found);
    // A letter goes to the search field, Tab does not leave the popover.
    assert!(!menu_key(&mut ui, &KeyInput::char("n"), &found).handled);
    assert!(menu_key(&mut ui, &named(KeyName::Tab), &found).handled);
    menu_key(&mut ui, &named(KeyName::Enter), &found);
    assert_eq!(ui.access.resource, "deployments");
    assert_eq!(ui.access.menu, None);
    assert_eq!(ui.access.selected, None);

    open_menu(&mut ui, Field::Verb);
    menu_key(&mut ui, &named(KeyName::Escape), &[]);
    assert_eq!(ui.access.menu, None);
    assert_eq!(ui.access.verb, "create");
}

/// Several groups are picked in a row; another account starts without them.
#[test]
fn the_groups_stay_open_and_go_with_their_account() {
    let mut ui = account_ui();
    pick(&mut ui, Pick::Account(Account::user("alice@example.com")));
    toggle_menu(&mut ui, Field::Groups);
    pick(&mut ui, Pick::Group("sre".to_string()));
    pick(&mut ui, Pick::Group("ops".to_string()));
    assert!(ui.access.menu.is_some());
    assert_eq!(ui.access.groups, ["sre", "ops"]);
    pick(&mut ui, Pick::Group("sre".to_string()));
    assert_eq!(ui.access.groups, ["ops"]);
    toggle_menu(&mut ui, Field::Groups);
    assert_eq!(ui.access.menu, None);

    pick(&mut ui, Pick::Account(Account::user("alice@example.com")));
    assert_eq!(ui.access.groups, ["ops"]);
    pick(&mut ui, Pick::Account(Account::user("bob@example.com")));
    assert!(ui.access.groups.is_empty());
    pick(&mut ui, Pick::Group("ops".to_string()));
    pick(&mut ui, Pick::You);
    assert_eq!((ui.access.account, ui.access.groups), (None, Vec::new()));
}

// ---------------------------------------------------------------- the keys

#[test]
fn the_keys_move_through_the_rows_and_unfold_them() {
    let report = who_report();
    let mut ui = access_ui();
    let row = |ui: &UiState| ui.access.selected.clone().unwrap_or_default();
    let down = press(&mut ui, &report, KeyInput::char("j"));
    assert_eq!(row(&ui), "rgt-people-User-/alice@example.com");
    assert_eq!(down.effects, [Effect::RevealIssue(row(&ui))]);
    press(&mut ui, &report, named(KeyName::ArrowDown));
    assert_eq!(row(&ui), "rgt-people-Group-/payments-devs");

    // → shows its two rights, ← inside of them folds it again.
    press(&mut ui, &report, named(KeyName::ArrowRight));
    press(&mut ui, &report, named(KeyName::ArrowRight));
    press(&mut ui, &report, KeyInput::char("j"));
    assert_eq!(row(&ui), "rgt-people-Group-/payments-devs#0");
    press(&mut ui, &report, named(KeyName::ArrowLeft));
    assert_eq!(row(&ui), "rgt-people-Group-/payments-devs");
    assert!(ui.access.unfolded.is_empty());

    // The folded lines are rows too, and the ends hold.
    press(&mut ui, &report, named(KeyName::End));
    assert_eq!(row(&ui), "rgt-fold-kubernetes");
    press(&mut ui, &report, KeyInput::char("j"));
    assert_eq!(row(&ui), "rgt-fold-kubernetes");
    press(&mut ui, &report, named(KeyName::Enter));
    press(&mut ui, &report, KeyInput::char("j"));
    assert_eq!(
        row(&ui),
        "rgt-kubernetes-User-/system:controller:controller-1"
    );
    press(&mut ui, &report, named(KeyName::Home));
    assert_eq!(row(&ui), "rgt-people-Group-/sre");
    press(&mut ui, &report, KeyInput::char("k"));
    assert_eq!(row(&ui), "rgt-people-Group-/sre");
}

#[test]
fn the_keys_change_the_question_and_read_again() {
    let report = who_report();
    let mut ui = access_ui();
    let next = press(&mut ui, &report, KeyInput::char("n"));
    assert_eq!(ui.access.asked, Asked::OpenShell);
    // No ring stays on the question clicked before.
    assert_eq!(next.effects, [Effect::Focus(FocusTarget::Table)]);
    for _ in 0..5 {
        press(&mut ui, &report, KeyInput::char("n"));
    }
    assert_eq!(ui.access.asked, Asked::ReadSecrets);

    let again = press(&mut ui, &report, KeyInput::char("r"));
    assert_eq!(again.effects, refresh());

    press(&mut ui, &report, KeyInput::char("2"));
    assert_eq!(ui.access.tab, AccessTab::Account);
    let nothing = press(&mut ui, &report, KeyInput::char("n"));
    assert_eq!(ui.access.asked, Asked::ReadSecrets);
    assert_eq!(nothing.effects, [], "no question to pick on this tab");
    press(&mut ui, &report, KeyInput::char("/"));
    assert_eq!(
        ui.access.menu.as_ref().map(|menu| menu.field),
        Some(Field::Account)
    );
    close_menu(&mut ui);
    press(&mut ui, &report, KeyInput::char("1"));
    assert_eq!(ui.access.tab, AccessTab::Who);
}

/// Enter opens the rights of an account, then the role behind one of them; ⌘[ walks back.
#[test]
fn enter_goes_from_an_account_to_its_role_and_back_again() {
    let mut ui = access_ui();
    let who = who_report();
    for _ in 0..6 {
        press(&mut ui, &who, KeyInput::char("j"));
    }
    press(&mut ui, &who, named(KeyName::Enter));
    let api = Account::service_account("payments", "api");
    assert_eq!(ui.access.tab, AccessTab::Account);
    assert_eq!(ui.access.account, Some(api.clone()));
    assert_eq!(ui.access.selected, None);

    press(&mut ui, &account_report(), named(KeyName::Enter));
    assert_eq!(
        ui.detail.as_ref().map(|detail| detail.key.clone()),
        Some(ObjectKey::namespaced(
            Kind::Resource(ResourceId::of(RBAC_GROUP, "roles")),
            "payments",
            "api-secrets",
        ))
    );

    go_back(&mut ui);
    assert!(ui.detail.is_none());
    assert_eq!(
        (ui.screen, ui.access.tab, &ui.access.account),
        (Screen::Access, AccessTab::Account, &Some(api))
    );
    let first = right_id("rgt-right", &account_answer().rows[0]);
    assert_eq!(ui.access.selected, Some(first));
    go_back(&mut ui);
    assert_eq!(ui.access.tab, AccessTab::Who);
    assert_eq!(
        ui.access.selected.as_deref(),
        Some("rgt-accounts-ServiceAccount-payments/api")
    );
}

/// A click on a row does what Enter does, but a right only unfolds: its names are the links.
#[test]
fn a_click_opens_an_account_and_unfolds_a_right() {
    let rows = |report: &AccessReport, ui: &UiState| -> Vec<Box<Row>> {
        french(report, &ui.access)
            .lines
            .into_iter()
            .filter_map(|line| match line {
                Line::Row(row) => Some(row),
                _ => None,
            })
            .collect()
    };
    let mut ui = access_ui();
    let who = rows(&who_report(), &ui);
    click(&mut ui, &who[0]);
    assert_eq!(ui.access.account, Some(Account::group("sre")));

    let mut ui = account_ui();
    let account = rows(&account_report(), &ui);
    // One binding, one resource: nothing more to show.
    click(&mut ui, &account[0]);
    assert!(ui.access.unfolded.is_empty() && ui.detail.is_none());
    let last = account
        .iter()
        .rfind(|row| row.icon.is_some())
        .expect("a right");
    click(&mut ui, last);
    assert!(ui.access.unfolded.contains(&last.id));

    let role = account[1].role.opens.clone().expect("a role");
    link_click(&mut ui, &account[1].id, role.clone(), &kinds());
    assert_eq!(ui.detail.map(|detail| detail.key), Some(role));
    assert_eq!(ui.access.selected.as_ref(), Some(&account[1].id));
}

/// "Its rights" from another screen, the entry of the sidebar after it, another context.
#[test]
fn the_page_opens_on_an_account_from_anywhere() {
    let mut ui = UiState {
        focus: Region::Table,
        namespace: NamespaceFilter::from_names(["payments".to_string()]),
        ..UiState::default()
    };
    let start = ui.screen;
    open_rights(&mut ui, Account::service_account("payments", "api"));
    assert_eq!(
        (ui.screen, ui.access.tab),
        (Screen::Access, AccessTab::Account)
    );
    go_back(&mut ui);
    assert_eq!(ui.screen, start);

    // The entry asks who has a right, with the right that was asked for.
    ui.access.asked = Asked::Delete;
    crate::keys::go_to(&mut ui, Screen::Access);
    assert_eq!(
        (ui.access.tab, ui.access.asked),
        (AccessTab::Who, Asked::Delete)
    );
    let next = ui.access.for_new_context();
    assert_eq!((next.account, next.asked), (None, Asked::Delete));
}
