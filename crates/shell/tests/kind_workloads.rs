//! What the app does with the objects of a real cluster without any operator: a workload
//! changed and rolled back, objects created from a text, who has which right, what stands
//! before an upgrade, and why a Service or an Ingress does not answer.
//!
//! Opt-in: `KD_IT_KIND=1 KD_IT_TOOLS=plain` after `tests/kind/it.sh up` and
//! `tests/kind/it.sh load` (its restricted account; see `kind_support`); the cluster pulls
//! the image of `tests/kind/tools.env`.

mod kind_support;

use kd_api::access::{
    AccessAnswer, AccessPlace, AccessQuery, AccessQuestion, AccessReport, Account, HolderList,
    RbacList, RightGroup, SensitiveRight,
};
use kd_api::codes::param;
use kd_api::create::CreateObject;
use kd_api::edit::EditDraft;
use kd_api::reach::{BreakKind, Reach, ReachState};
use kd_api::rollout::{RolloutHistory, RolloutState};
use kd_api::upgrade::{Finding, FindingWhat, UpgradeReport};
use kd_api::{Code, Command, Event, Kind, ObjectKey, ProtectedAction};
use kind_support::drive::{
    LONG, Session, apply, assert_applied, deployment, field, kubectl_with, namespace, object,
    secret_value, until, wants,
};
use kind_support::{CONTEXT, NS_APP, kubectl, restricted_kubeconfig};

/// A Deployment of one Pod that never stops by itself.
fn sleeper(ns: &str, name: &str, version: &str) -> String {
    format!(
        "apiVersion: apps/v1\n\
         kind: Deployment\n\
         metadata: {{name: {name}, namespace: {ns}}}\n\
         spec:\n\
         \x20 selector: {{matchLabels: {{app: {name}}}}}\n\
         \x20 template:\n\
         \x20   metadata: {{labels: {{app: {name}}}}}\n\
         \x20   spec:\n\
         \x20     terminationGracePeriodSeconds: 0\n\
         \x20     containers:\n\
         \x20       - name: main\n\
         \x20         image: __IMAGE__\n\
         \x20         command: [sleep, '86400']\n\
         \x20         env: [{{name: VERSION, value: {version}}}]\n"
    )
}

fn rolled_out(ns: &str, name: &str) {
    let what = format!("deployment/{name}");
    kubectl(&["-n", ns, "rollout", "status", &what, "--timeout=300s"]);
}

/// The versions of the Deployment `key`, once there are `count` of them and the newest runs.
fn versions(session: &mut Session, key: &ObjectKey, count: usize) -> RolloutHistory {
    until("the versions", LONG, || {
        session.send(Command::CloseDetail);
        session.send(Command::OpenDetail { key: key.clone() });
        let read = session.next("the versions", LONG, |event| {
            matches!(event, Event::RolloutUpdated { deployment, state }
                if deployment == key && *state != RolloutState::Reading)
        });
        let Event::RolloutUpdated {
            state: RolloutState::Read { history },
            ..
        } = read
        else {
            panic!("{read:?}");
        };
        let settled = history
            .revisions
            .first()
            .is_some_and(|newest| newest.current && newest.ready == newest.pods && newest.pods > 0);
        (history.revisions.len() == count && settled).then_some(history)
    })
}

#[test]
fn a_deployment_is_scaled_restarted_and_rolled_back() {
    let test = "a_deployment_is_scaled_restarted_and_rolled_back";
    if !wants(test, "plain") {
        return;
    }
    let ns = "kd-it-rollback";
    namespace(ns);
    for version in ["one", "two"] {
        apply(&sleeper(ns, "api", version));
        rolled_out(ns, "api");
    }
    let api = deployment(ns, "api");
    let version = || {
        field(
            ns,
            "deployment/api",
            "{.spec.template.spec.containers[0].env[0].value}",
        )
    };
    let mut session = Session::start();
    let before = versions(&mut session, &api, 2);
    let numbers: Vec<u64> = before.revisions.iter().map(|v| v.revision).collect();
    assert_eq!(numbers, [2, 1]);
    assert!(!before.paused && before.argo_cd.is_none());

    session.act(ProtectedAction::Scale {
        object: api.clone(),
        replicas: 2,
    });
    rolled_out(ns, "api");
    let replicas = field(ns, "deployment/api", "{.status.readyReplicas}");
    assert_eq!(replicas, "2");

    // Back to the version before, as `kubectl rollout undo` goes.
    let back = ProtectedAction::Rollback {
        object: api.clone(),
        revision: None,
    };
    let popup = session.popup(back, |request| {
        let facts = request.write.as_ref();
        facts.is_some_and(|facts| facts.rollback.is_some())
    });
    let facts = popup.write.and_then(|facts| facts.rollback).expect("facts");
    assert_eq!((facts.from, facts.to), (Some(2), 1));
    assert_eq!(facts.changes.len(), 1, "{:?}", facts.changes);
    assert_eq!(version(), "two", "nothing before the button");
    assert_applied(&session.press(popup.request));
    assert_eq!(version(), "one");
    rolled_out(ns, "api");
    let after = versions(&mut session, &api, 2);
    let numbers: Vec<u64> = after.revisions.iter().map(|v| v.revision).collect();
    assert_eq!(numbers, [3, 2], "the first one became the third");

    // A restart is a new version with the same template but its time.
    session.act(ProtectedAction::Restart {
        object: api.clone(),
    });
    rolled_out(ns, "api");
    versions(&mut session, &api, 3);
    assert_eq!(version(), "one");
    session.end(&[]);
}

fn names(objects: &[CreateObject]) -> Vec<&str> {
    objects.iter().map(|object| object.name.as_str()).collect()
}

/// The answer of the cluster to `text`: the popup, or the problems.
fn check(session: &mut Session, text: &str) -> Event {
    session.send(Command::ReviewCreate {
        draft: EditDraft::new(text.to_string()),
    });
    session.next("the check", LONG, |event| {
        matches!(
            event,
            Event::CreateConfirmationRequired { .. } | Event::CreateRejected { .. }
        )
    })
}

#[test]
fn objects_are_created_from_a_text_after_a_check() {
    let test = "objects_are_created_from_a_text_after_a_check";
    if !wants(test, "plain") {
        return;
    }
    const PASSWORD: &str = "kd-it-witness-created-from-a-text";
    let ns = "kd-it-create";
    namespace(ns);
    let image = kind_support::drive::image();
    let text = format!(
        "apiVersion: v1\n\
         kind: Secret\n\
         metadata: {{name: db, namespace: {ns}}}\n\
         stringData: {{password: {PASSWORD}}}\n\
         ---\n{}",
        sleeper(ns, "api", "one").replace("__IMAGE__", &image)
    );
    let mut session = Session::start();

    // A field that does not exist: the API server says which, nothing is created.
    let wrong = check(&mut session, &text.replace("command:", "comand:"));
    let Event::CreateRejected { problems, .. } = &wrong else {
        panic!("{wrong:?}");
    };
    assert_eq!(problems.len(), 1, "{problems:?}");
    let said = format!("{:?}", problems[0]);
    assert!(said.contains("comand"), "{said}");
    let there = |what: &str| field(ns, what, "{.metadata.name}");
    assert_eq!(there("secret/db"), "");

    let answer = check(&mut session, &text);
    let Event::CreateConfirmationRequired { confirmation } = answer else {
        panic!("{answer:?}");
    };
    assert_eq!(confirmation.context, CONTEXT);
    assert_eq!(names(&confirmation.objects), ["db", "api"]);
    assert_eq!(there("secret/db"), "", "a check creates nothing");
    session.send(Command::ConfirmCreate {
        request: confirmation.request,
    });
    let done = session.next("the end", LONG, |event| {
        matches!(event, Event::CreateFinished { .. })
    });
    let Event::CreateFinished { report } = done else {
        unreachable!("matched above");
    };
    assert!(report.is_complete(), "{report:?}");
    assert_eq!(names(&report.created), ["db", "api"]);
    assert_eq!(secret_value(ns, "db", "password"), PASSWORD);
    rolled_out(ns, "api");

    // Both are there now: refused, never changed.
    let again = check(&mut session, &text);
    let Event::CreateRejected { problems, .. } = &again else {
        panic!("{again:?}");
    };
    let codes: Vec<Code> = problems.iter().map(|problem| problem.code).collect();
    assert_eq!(codes, [Code::CreateExists, Code::CreateExists]);
    session.end(&[PASSWORD]);
}

/// The answer to `query`, once the roles were read.
fn access(session: &mut Session, query: AccessQuery) -> Box<AccessReport> {
    session.send(Command::AskAccess {
        query: query.clone(),
    });
    let answer = session.next("the rights", LONG, |event| {
        matches!(event, Event::AccessUpdated { report }
            if !report.reading && report.query == query)
    });
    let Event::AccessUpdated { report } = answer else {
        unreachable!("matched above");
    };
    report
}

#[test]
fn the_rights_are_those_kubectl_says() {
    if !wants("the_rights_are_those_kubectl_says", "plain") {
        return;
    }
    let ns = "kd-it-access";
    namespace(ns);
    kubectl(&["-n", ns, "create", "serviceaccount", "robot"]);
    kubectl(&[
        "-n",
        ns,
        "create",
        "role",
        "secrets",
        "--verb=get,list",
        "--resource=secrets",
    ]);
    let robot = format!("--serviceaccount={ns}:robot");
    let of_role = ["create", "rolebinding", "robot", "--role=secrets", &robot];
    kubectl(&[&["-n", ns][..], &of_role].concat());
    let dev = [
        "create",
        "rolebinding",
        "dev",
        "--role=secrets",
        "--user=dev",
    ];
    kubectl(&[&["-n", ns][..], &dev].concat());

    // Who reads the Secrets of the namespace.
    let account = Account::service_account(ns, "robot");
    let mut session = Session::start();
    let report = access(
        &mut session,
        AccessQuery::Who {
            question: AccessQuestion::ReadSecrets,
            namespaces: vec![ns.to_string()],
        },
    );
    assert_eq!(report.gaps, []);
    let Some(AccessAnswer::Who(who)) = &report.answer else {
        panic!("{report:?}");
    };
    let held = |list: &HolderList, account: &Account| {
        let mut rows = list.rows.iter();
        rows.any(|row| row.account == *account)
    };
    assert!(held(&who.people, &Account::user("dev")), "{who:#?}");
    assert!(held(&who.service_accounts, &account), "{who:#?}");

    // What the account can do: its Role, and what every account may.
    let report = access(
        &mut session,
        AccessQuery::Account {
            account,
            groups: Vec::new(),
        },
    );
    let Some(AccessAnswer::Account(answer)) = &report.answer else {
        panic!("{report:?}");
    };
    assert!(!answer.unlimited);
    let (every, own): (Vec<_>, Vec<_>) = answer.rows.iter().partition(|row| {
        let mut sources = row.sources.iter();
        sources.all(|source| source.group.is_some())
    });
    // Kubernetes lets every account ask about itself, and says by which group.
    let by_group: Vec<(&str, &str)> = every
        .iter()
        .flat_map(|row| &row.sources)
        .filter_map(|source| Some((&*source.binding.name, source.group.as_deref()?)))
        .collect();
    // TEMPORARY: the same question asked with `any` was answered no on the runner.
    let mut sources = every.iter().flat_map(|row| &row.sources);
    let any = sources.any(|source| {
        source.binding.name == "system:basic-user"
            && source.group.as_deref() == Some("system:authenticated")
    });
    eprintln!(
        "diagnostic: any={any} every={} own={} by_group={by_group:?}",
        every.len(),
        own.len()
    );
    for row in &answer.rows {
        for source in &row.sources {
            eprintln!(
                "diagnostic: {:?} some={} name={} group={}",
                source.binding.name,
                source.group.is_some(),
                source.binding.name == "system:basic-user",
                source.group.as_deref() == Some("system:authenticated")
            );
        }
    }
    assert!(
        by_group.contains(&("system:basic-user", "system:authenticated")),
        "{by_group:?}"
    );
    let [row] = own.as_slice() else {
        panic!("one row of its own: {answer:#?}");
    };
    assert_eq!(
        row.group,
        RightGroup::Sensitive(SensitiveRight::ReadSecrets)
    );
    assert_eq!(row.place, AccessPlace::Namespaces(vec![ns.to_string()]));
    let subject = format!("--as=system:serviceaccount:{ns}:robot");
    let can = ["auth", "can-i", "list", "secrets", "-n", ns, &subject];
    assert_eq!(kubectl(&can).trim(), "yes");
    session.end(&[]);
}

#[test]
fn a_restricted_account_is_told_what_it_cannot_do() {
    let test = "a_restricted_account_is_told_what_it_cannot_do";
    if !wants(test, "plain") {
        return;
    }
    let mut session = Session::with(&restricted_kubeconfig(), None);
    let report = access(
        &mut session,
        AccessQuery::Who {
            question: AccessQuestion::ReadSecrets,
            namespaces: vec![NS_APP.to_string()],
        },
    );
    // The four lists of the rights are refused, each with its command.
    let refused: Vec<RbacList> = report.gaps.iter().map(|gap| gap.list).collect();
    assert_eq!(refused, RbacList::ALL);
    assert!(report.gaps.iter().all(|gap| {
        gap.code == Code::AccessForbidden
            && gap.params.get(param::USER).map(String::as_str) == Some(kind_support::SA_USER)
    }));

    // It sees a Pod and cannot delete it: the command says which right is missing.
    let pods = session.host.pods();
    let pod = until("a Pod", LONG, || {
        let view = pods.load();
        view.window(0, 1).next().map(|row| row.key.clone())
    });
    let popup = session.ask(ProtectedAction::Delete {
        object: pod.clone(),
    });
    let Event::ConfirmationRequired { request } = popup else {
        panic!("{popup:?}");
    };
    let answer = session.press(request.request);
    let Event::DeleteFailed { code, params, .. } = &answer else {
        panic!("{answer:?}");
    };
    assert_eq!(*code, Code::DeleteForbidden);
    let command = params.get(param::COMMAND).expect("its command");
    assert!(
        command.starts_with("kubectl auth can-i delete pods"),
        "{command}"
    );
    let there = field(NS_APP, &format!("pod/{}", pod.name), "{.metadata.name}");
    assert_eq!(there, pod.name);
    session.end(&[]);
}

/// The page before an upgrade, once it read everything.
fn upgrade(session: &mut Session) -> Box<UpgradeReport> {
    session.send(Command::AskUpgrade { target: None });
    let answer = session.next("the page before an upgrade", LONG, |event| {
        matches!(event, Event::UpgradeUpdated { report }
            if !report.reading
                && report.answer.as_ref().is_some_and(|answer| !answer.apis.reading_calls))
    });
    let Event::UpgradeUpdated { report } = answer else {
        unreachable!("matched above");
    };
    report
}

#[test]
fn the_page_before_an_upgrade_finds_what_blocks_it() {
    let test = "the_page_before_an_upgrade_finds_what_blocks_it";
    if !wants(test, "plain") {
        return;
    }
    let ns = "kd-it-upgrade";
    namespace(ns);
    apply(&sleeper(ns, "single", "one"));
    // A budget that lets no Pod go, a Pod nothing makes again, and a webhook whose Service is
    // not there (for no request at all: no namespace has its label).
    apply(&format!(
        "apiVersion: policy/v1\n\
         kind: PodDisruptionBudget\n\
         metadata: {{name: never, namespace: {ns}}}\n\
         spec: {{minAvailable: 1, selector: {{matchLabels: {{app: single}}}}}}\n\
         ---\n\
         apiVersion: v1\n\
         kind: Pod\n\
         metadata: {{name: alone, namespace: {ns}}}\n\
         spec:\n\
         \x20 terminationGracePeriodSeconds: 0\n\
         \x20 containers: [{{name: main, image: __IMAGE__, command: [sleep, '86400']}}]\n\
         ---\n\
         apiVersion: admissionregistration.k8s.io/v1\n\
         kind: ValidatingWebhookConfiguration\n\
         metadata: {{name: kd-it-down}}\n\
         webhooks:\n\
         \x20 - name: down.kd-it.test\n\
         \x20   admissionReviewVersions: [v1]\n\
         \x20   sideEffects: None\n\
         \x20   failurePolicy: Fail\n\
         \x20   namespaceSelector: {{matchLabels: {{kd-it/never: 'true'}}}}\n\
         \x20   rules: [{{apiGroups: [''], apiVersions: [v1], operations: [CREATE], resources: [pods]}}]\n\
         \x20   clientConfig: {{service: {{name: gone, namespace: {ns}, path: /}}}}\n"
    ));
    rolled_out(ns, "single");
    kubectl(&[
        "-n",
        ns,
        "wait",
        "--for=condition=Ready",
        "pod/alone",
        "--timeout=300s",
    ]);
    until("the budget", LONG, || {
        let allowed = "{.status.disruptionsAllowed} {.status.currentHealthy}";
        (field(ns, "poddisruptionbudget/never", allowed) == "0 1").then_some(())
    });

    let mut session = Session::start();
    let report = upgrade(&mut session);
    assert_eq!(report.gaps, [], "everything is read");
    let answer = report.answer.as_ref().expect("the version is known");
    let server = kubectl(&[
        "get",
        "node",
        "-o",
        "jsonpath={.items[0].status.nodeInfo.kubeletVersion}",
    ]);
    let minor = kd_api::upgrade::Minor::parse(&server).expect("a version");
    assert_eq!((answer.current, answer.target), (minor, minor.next()));
    let kubelets = answer.versions.kubelets.as_ref().expect("the nodes");
    assert_eq!((kubelets.len(), kubelets[0].minor), (1, minor));
    let about = |findings: &[Finding], name: &str, what: fn(&FindingWhat) -> bool| {
        findings.iter().any(|finding| {
            let mut objects = finding.about.objects.iter();
            what(&finding.what) && objects.any(|object| object.name == name)
        })
    };
    let drain = &answer.drain.findings.rows;
    assert!(
        about(drain, "never", |what| matches!(
            what,
            FindingWhat::BudgetNever { .. }
        )),
        "{drain:#?}"
    );
    assert!(
        about(drain, "alone", |what| *what == FindingWhat::NoController),
        "{drain:#?}"
    );
    let webhooks = &answer.webhooks.findings.rows;
    assert!(
        about(webhooks, "kd-it-down", |what| {
            matches!(what, FindingWhat::WebhookDown { .. })
        }),
        "{webhooks:#?}"
    );
    session.send(Command::LeaveUpgrade);
    kubectl(&["delete", "validatingwebhookconfiguration", "kd-it-down"]);
    session.end(&[]);
}

/// The way of a request through `key`, once `wanted`.
fn reach(
    session: &mut Session,
    key: &ObjectKey,
    what: &str,
    wanted: impl Fn(&Reach) -> bool,
) -> Reach {
    until(what, LONG, || {
        session.send(Command::CloseDetail);
        session.send(Command::OpenDetail { key: key.clone() });
        let read = session.next("the way", LONG, |event| {
            matches!(event, Event::ReachUpdated { object, state }
                if object == key && *state != ReachState::Reading)
        });
        let Event::ReachUpdated {
            state: ReachState::Read { reach },
            ..
        } = read
        else {
            panic!("{read:?}");
        };
        wanted(&reach).then_some(*reach)
    })
}

fn breaks(reach: &Reach) -> Vec<&BreakKind> {
    reach.breaks.iter().map(|found| &found.what).collect()
}

#[test]
fn a_service_and_an_ingress_say_where_a_request_stops() {
    let test = "a_service_and_an_ingress_say_where_a_request_stops";
    if !wants(test, "plain") {
        return;
    }
    let ns = "kd-it-reach";
    namespace(ns);
    let serving = sleeper(ns, "web", "one")
        .replace("[sleep, '86400']", "[httpd, -f, -p, '8080']")
        .replace(
            "env:",
            "ports: [{name: http, containerPort: 8080}]\n          env:",
        );
    apply(&serving);
    rolled_out(ns, "web");
    apply(&format!(
        "apiVersion: v1\n\
         kind: Service\n\
         metadata: {{name: web, namespace: {ns}}}\n\
         spec: {{selector: {{app: web}}, ports: [{{port: 80, targetPort: http}}]}}\n\
         ---\n\
         apiVersion: v1\n\
         kind: Service\n\
         metadata: {{name: typo, namespace: {ns}}}\n\
         spec: {{selector: {{app: wbe}}, ports: [{{port: 80, targetPort: http}}]}}\n\
         ---\n\
         apiVersion: networking.k8s.io/v1\n\
         kind: Ingress\n\
         metadata: {{name: shop, namespace: {ns}}}\n\
         spec:\n\
         \x20 ingressClassName: gone\n\
         \x20 rules:\n\
         \x20   - host: shop.kd-it.test\n\
         \x20     http:\n\
         \x20       paths:\n\
         \x20         - {{path: /, pathType: Prefix, backend: {{service: {{name: absent, port: {{number: 80}}}}}}}}\n"
    ));
    let mut session = Session::start();
    let service = |name: &str| object("", "services", ns, name);

    let well = reach(&mut session, &service("web"), "a way to the end", |reach| {
        reach.breaks.is_empty()
    });
    assert!(!well.fails());
    assert_eq!(well.services.len(), 1);

    let lost = reach(&mut session, &service("typo"), "a break", |reach| {
        reach.fails()
    });
    assert_eq!(breaks(&lost)[0], &BreakKind::NoPodSelected);

    let ingress = object("networking.k8s.io", "ingresses", ns, "shop");
    let shop = reach(&mut session, &ingress, "the breaks", Reach::fails);
    let found = breaks(&shop);
    let class = BreakKind::ClassMissing {
        class: "gone".to_string(),
    };
    assert!(found.contains(&&class), "{found:?}");
    assert!(found.contains(&&BreakKind::ServiceMissing), "{found:?}");

    // Repaired, the Service says so.
    kubectl_with(
        &[
            "-n",
            ns,
            "patch",
            "service",
            "typo",
            "--patch-file=/dev/stdin",
        ],
        "{\"spec\": {\"selector\": {\"app\": \"web\"}}}",
    );
    reach(&mut session, &service("typo"), "the repair", |reach| {
        reach.breaks.is_empty()
    });
    assert_eq!(
        service("web").kind,
        Kind::Resource(kd_api::reach::services())
    );
    session.end(&[]);
}
