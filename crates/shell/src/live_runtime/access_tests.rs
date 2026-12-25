//! The page of the access rights over the in-process fake cluster: four lists when it asks
//! something and nothing before, no Secret, and a refusal with its command.

use kd_api::access::{AccessAnswer, AccessQuery, AccessQuestion, AccessReport, Account, RbacList};
use kd_api::codes::param;
use kd_api::{Code, Command, Event};
use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use serde_json::{Value, json};

use super::protected_tests::{CONTEXT, next_matching, send};
use super::tests::{Fixture, dataset_pods, pods_cluster, start_live, wait_live};
use crate::live::LiveHost;

const ROOT: &str = "/apis/rbac.authorization.k8s.io/v1";

fn path(list: RbacList) -> String {
    format!("{ROOT}/{}", list.plural())
}

fn serve(server: &FakeApiServer, list: RbacList, items: &[Value]) {
    let body = json!({"kind": "List", "metadata": {}, "items": items});
    server.always(
        RouteMatch::get(&path(list)).query("limit", "500"),
        FakeResponse::json(200, &body.to_string()),
    );
}

fn connected(fixture: &Fixture, server: &FakeApiServer) -> LiveHost {
    let host = start_live(fixture.config(Some(CONTEXT)), server);
    wait_live(&host, |status| status.connection.identity.is_confirmed());
    host
}

fn ask(host: &LiveHost, query: AccessQuery) -> AccessReport {
    send(host, Command::AskAccess { query });
    read(host)
}

/// The next report that waits for nothing.
fn read(host: &LiveHost) -> AccessReport {
    let event = next_matching(
        host,
        &mut Vec::new(),
        |event| matches!(event, Event::AccessUpdated { report } if !report.reading),
    );
    match event {
        Event::AccessUpdated { report } => *report,
        other => panic!("{other:?}"),
    }
}

fn secrets_of(namespace: &str) -> AccessQuery {
    AccessQuery::Who {
        question: AccessQuestion::ReadSecrets,
        namespaces: vec![namespace.to_string()],
    }
}

fn secret_reader() -> Value {
    json!({"metadata": {"name": "secret-reader"}, "rules": [
        {"apiGroups": [""], "resources": ["secrets"], "verbs": ["get"]},
    ]})
}

fn binding(namespace: Option<&str>, name: &str, subject: Value) -> Value {
    let metadata = match namespace {
        Some(namespace) => json!({"namespace": namespace, "name": name}),
        None => json!({"name": name}),
    };
    json!({
        "metadata": metadata,
        "roleRef": {"kind": "ClusterRole", "name": "secret-reader"},
        "subjects": [subject],
    })
}

#[test]
fn the_page_reads_the_roles_and_the_bindings_once() {
    let server = pods_cluster("jane", &dataset_pods(1));
    serve(&server, RbacList::ClusterRoles, &[secret_reader()]);
    serve(&server, RbacList::Roles, &[]);
    serve(
        &server,
        RbacList::ClusterRoleBindings,
        &[binding(
            None,
            "ops",
            json!({"kind": "Group", "name": "ops"}),
        )],
    );
    let default = json!({"kind": "ServiceAccount", "name": "default"});
    serve(
        &server,
        RbacList::RoleBindings,
        &[binding(Some("payments"), "app", default)],
    );
    let fixture = Fixture::new();
    let host = connected(&fixture, &server);
    let asked = || {
        RbacList::ALL
            .iter()
            .map(|list| {
                server
                    .requests_to(&path(*list))
                    .iter()
                    .filter(|request| request.query_value("limit").as_deref() == Some("500"))
                    .count()
            })
            .sum::<usize>()
    };
    assert_eq!(asked(), 0, "nothing before the page asks");

    let report = ask(&host, secrets_of("payments"));
    let Some(AccessAnswer::Who(answer)) = report.answer else {
        panic!("who");
    };
    assert_eq!(answer.people.rows[0].account, Account::group("ops"));
    let account = Account::service_account("payments", "default");
    assert_eq!(answer.service_accounts.rows[0].account, account);
    assert!(report.gaps.is_empty());
    assert_eq!(
        report.you.map(|you| you.account),
        Some(Account::user("jane"))
    );
    assert_eq!(asked(), 4);

    let report = ask(
        &host,
        AccessQuery::Account {
            account,
            groups: Vec::new(),
        },
    );
    let Some(AccessAnswer::Account(answer)) = report.answer else {
        panic!("an account");
    };
    assert_eq!(answer.rows.len(), 1);
    assert_eq!(asked(), 4, "the same roles answer");

    send(&host, Command::RefreshAccess);
    read(&host);
    assert_eq!(asked(), 8);
    for request in server.requests() {
        if request.path.contains("/secrets") {
            // The metadata the app follows, as before: never the content of one.
            let accept = request.accept().unwrap_or_default();
            assert!(accept.contains("PartialObjectMetadata"), "{accept}");
        }
    }
    send(&host, Command::LeaveAccess);
}

#[test]
fn a_refused_list_gives_the_command_to_check_the_permission() {
    let server = pods_cluster("jane", &dataset_pods(1));
    serve(&server, RbacList::ClusterRoles, &[secret_reader()]);
    serve(&server, RbacList::Roles, &[]);
    serve(&server, RbacList::RoleBindings, &[]);
    server.always(
        RouteMatch::get(&path(RbacList::ClusterRoleBindings)),
        FakeResponse::kube_status(403, "Forbidden", "no"),
    );
    let fixture = Fixture::new();
    let host = connected(&fixture, &server);

    let report = ask(&host, secrets_of("payments"));
    let [gap] = report.gaps.as_slice() else {
        panic!("one list is missing: {:?}", report.gaps);
    };
    assert_eq!(gap.list, RbacList::ClusterRoleBindings);
    assert_eq!(gap.code, Code::AccessForbidden);
    assert_eq!(
        gap.params.get(param::COMMAND).map(String::as_str),
        Some(
            format!(
                "kubectl auth can-i list clusterrolebindings.rbac.authorization.k8s.io \
                 --all-namespaces --context={CONTEXT}"
            )
            .as_str()
        ),
    );
    assert_eq!(
        gap.params.get(param::USER).map(String::as_str),
        Some("jane")
    );
}
