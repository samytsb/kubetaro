//! The reports of the scanners over the in-process fake cluster: nothing before the page
//! opens, the columns then the whole reports of the worst, a refusal with its command, the
//! reports of one workload; and no way to the reports of the secrets Trivy found.

use kd_api::compare::{CompareRequest, ComparedPlace};
use kd_api::resources::{KindListCell, ResourceId};
use kd_api::scans::{
    ContainerFinding, FlawSeverity, RuleSource, ScanRead, ScansReport, TRIVY_GROUP, WorkloadScans,
};
use kd_api::upgrade::GapWhy;
use kd_api::{Command, Event, EventMessage, Kind, ObjectKey};
use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use serde_json::{Value, json};

use super::protected_tests::{CONTEXT, next_matching, send};
use super::tests::{Fixture, pods_cluster, start_live, wait_live};
use crate::live::LiveHost;

const TRIVY: &str = "/apis/aquasecurity.github.io/v1alpha1";
const POLICY: &str = "/apis/wgpolicyk8s.io/v1alpha2";

/// What Trivy could have found in an image: nothing may ask for it, nothing may show it.
const MATCH: &str = "kd-witness-found-in-an-image";

/// Serves the kinds of the two tools, the one of the secrets found included.
pub(super) fn serve_kinds(server: &FakeApiServer) {
    let resource = |plural: &str, kind: &str, scope: &str| {
        json!({"resource": plural, "responseKind": {"kind": kind}, "scope": scope,
               "verbs": ["get", "list", "watch", "patch", "delete"]})
    };
    let group = |name: &str, version: &str, resources: Vec<Value>| {
        json!({"metadata": {"name": name},
               "versions": [{"version": version, "resources": resources}]})
    };
    let apis = json!({"kind": "APIGroupDiscoveryList", "items": [
        group("apps", "v1", vec![resource("deployments", "Deployment", "Namespaced")]),
        group(TRIVY_GROUP, "v1alpha1", vec![
            resource("vulnerabilityreports", "VulnerabilityReport", "Namespaced"),
            resource("configauditreports", "ConfigAuditReport", "Namespaced"),
            resource("exposedsecretreports", "ExposedSecretReport", "Namespaced"),
            resource("clusterexposedsecretreports", "ClusterExposedSecretReport", "Cluster"),
        ]),
        group("wgpolicyk8s.io", "v1alpha2", vec![
            resource("policyreports", "PolicyReport", "Namespaced"),
        ]),
    ]});
    server.always(
        RouteMatch::get("/apis"),
        FakeResponse::json(200, &apis.to_string()),
    );
}

/// A table as the API server writes it for a CRD: the name of the object first, then the columns
/// of the CRD, which can have one called "Name" too.
fn table(columns: &[&str], rows: &[(Value, Value)]) -> FakeResponse {
    let columns: Vec<Value> = std::iter::once(&"Name")
        .chain(columns)
        .map(|name| json!({"name": name, "type": "string"}))
        .collect();
    let rows: Vec<Value> = rows
        .iter()
        .map(|(cells, metadata)| {
            let mut cells = cells.clone();
            let cells = cells.as_array_mut().expect("cells");
            cells.insert(0, metadata["name"].clone());
            json!({"cells": cells, "object":
                {"kind": "PartialObjectMetadata", "metadata": metadata}})
        })
        .collect();
    let body = json!({"kind": "Table", "metadata": {}, "columnDefinitions": columns,
                      "rows": rows});
    FakeResponse::json(200, &body.to_string())
}

/// A Deployment `api` of one Pod, its two reports, and the checks refused.
fn cluster() -> FakeApiServer {
    let pod = json!({
        "metadata": {
            "namespace": "payments", "name": "api-7d9f8b6c5d-x2x4z", "resourceVersion": "1",
            "uid": "7b3c1f0e-5a7d-4c1e-9d55-0a4f6b1c2d3e",
            "labels": {"pod-template-hash": "7d9f8b6c5d"},
            "ownerReferences": [{"kind": "ReplicaSet", "name": "api-7d9f8b6c5d",
                "uid": "7b3c1f0e-5a7d-4c1e-9d55-0a4f6b1c2d3f", "controller": true}],
        },
        "spec": {"containers": [{"name": "app", "image": "shop/api:2.4"}]},
        "status": {"phase": "Running"},
    });
    let server = pods_cluster("jane", &[pod]);
    serve_kinds(&server);
    let at = "2026-07-19T12:00:00Z";
    let images = table(
        &[
            "Repository",
            "Tag",
            "Critical",
            "High",
            "Medium",
            "Low",
            "Unknown",
        ],
        &[(
            json!(["shop/api", "2.4", 1, 0, 0, 0, 0]),
            json!({"name": "flaws", "namespace": "payments", "creationTimestamp": at,
                   "labels": {"trivy-operator.container.name": "app"},
                   "ownerReferences": [{"kind": "ReplicaSet", "name": "api-7d9f8b6c5d",
                                        "controller": true}]}),
        )],
    );
    let policies = table(
        &["Kind", "Name", "Pass", "Fail", "Warn", "Error", "Skip"],
        &[(
            json!(["Deployment", "api", 3, 1, 0, 0, 0]),
            json!({"name": "rules", "namespace": "payments", "creationTimestamp": at}),
        )],
    );
    let whole = json!({
        "kind": "VulnerabilityReport", "metadata": {"name": "flaws", "namespace": "payments"},
        "report": {"artifact": {"repository": "shop/api", "tag": "2.4"}, "updateTimestamp": at,
            "vulnerabilities": [{"vulnerabilityID": "CVE-2026-0001", "resource": "openssl",
                "installedVersion": "3.0.1", "fixedVersion": "3.0.2", "severity": "CRITICAL",
                "title": "openssl: a flaw", "class": "os-pkgs"}]},
    });
    let rules = json!({
        "kind": "PolicyReport", "metadata": {"name": "rules", "namespace": "payments"},
        "scope": {"apiVersion": "apps/v1", "kind": "Deployment", "name": "api",
                  "namespace": "payments"},
        "results": [{"source": "kyverno", "policy": "require-probes", "rule": "probes",
                     "result": "fail", "message": "probes are required", "severity": "medium"}],
    });
    for prefix in ["", "/namespaces/payments"] {
        for (path, answer) in [
            (format!("{TRIVY}{prefix}/vulnerabilityreports"), &images),
            (format!("{POLICY}{prefix}/policyreports"), &policies),
        ] {
            server.always(RouteMatch::get(&path), answer.clone());
        }
        server.always(
            RouteMatch::get(&format!("{TRIVY}{prefix}/configauditreports")),
            FakeResponse::kube_status(403, "Forbidden", "no"),
        );
    }
    for (path, body) in [
        (
            format!("{TRIVY}/namespaces/payments/vulnerabilityreports/flaws"),
            whole,
        ),
        (
            format!("{POLICY}/namespaces/payments/policyreports/rules"),
            rules,
        ),
    ] {
        server.always(
            RouteMatch::get(&path),
            FakeResponse::json(200, &body.to_string()),
        );
    }
    server
}

fn connected(fixture: &Fixture, server: &FakeApiServer) -> LiveHost {
    let host = start_live(fixture.config(Some(CONTEXT)), server);
    wait_live(&host, |status| {
        status.connection.identity.is_confirmed() && status.object_count(Kind::Pod) == 1
    });
    host
}

/// The kinds of the cluster, once it said them.
fn served(cell: &KindListCell) -> std::sync::Arc<kd_api::resources::KindList> {
    let deadline = std::time::Instant::now() + super::tests::STEP;
    loop {
        let list = cell.load();
        if list.discovered_at.is_some() {
            return list;
        }
        assert!(std::time::Instant::now() < deadline, "discovery never ends");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn page(host: &LiveHost) -> ScansReport {
    let done = |report: &ScansReport| !report.reading && !report.reading_whole;
    let event = next_matching(
        host,
        &mut Vec::new(),
        |event| matches!(event, Event::ScansUpdated { report } if done(report)),
    );
    match event {
        Event::ScansUpdated { report } => *report,
        other => panic!("{other:?}"),
    }
}

fn tab(host: &LiveHost) -> WorkloadScans {
    let event = next_matching(
        host,
        &mut Vec::new(),
        |event| matches!(event, Event::WorkloadScansUpdated { scans } if !scans.reading),
    );
    match event {
        Event::WorkloadScansUpdated { scans } => *scans,
        other => panic!("{other:?}"),
    }
}

/// The requests for a report of one of the tools.
fn asked(server: &FakeApiServer) -> Vec<String> {
    server
        .requests()
        .into_iter()
        .map(|request| request.path)
        .filter(|path| path.contains("report"))
        .collect()
}

#[test]
fn the_page_and_the_tab_read_the_reports_when_they_open() {
    let server = cluster();
    let fixture = Fixture::new();
    let host = connected(&fixture, &server);
    served(&host.kinds());
    assert_eq!(asked(&server), [""; 0], "nothing before the page opens");

    let namespaces = Vec::new();
    send(&host, Command::AskScans { namespaces });
    let report = page(&host);
    let [api] = report.images.as_slice() else {
        panic!("one image runs: {report:?}");
    };
    assert_eq!(api.image, "shop/api:2.4");
    assert_eq!(api.runs[0].kind, "Deployment");
    let fixes = api.fixes.as_ref().expect("its report was read");
    assert_eq!(fixes.fixable.critical, 1);
    let [rule] = report.rules.as_slice() else {
        panic!("one rule is broken: {report:?}");
    };
    assert_eq!(rule.policy, "require-probes");
    assert_eq!(rule.source, RuleSource::Policy("kyverno".to_string()));
    let [gap] = report.gaps.as_slice() else {
        panic!("the checks are refused: {report:?}");
    };
    assert_eq!((gap.read, gap.why), (ScanRead::Checks, GapWhy::Forbidden));
    assert_eq!(gap.user.as_deref(), Some("jane"));
    assert_eq!(
        gap.command,
        Some(format!(
            "kubectl auth can-i list configauditreports.aquasecurity.github.io \
             --all-namespaces --context={CONTEXT}"
        ))
    );
    assert_eq!(asked(&server).len(), 3 + 2, "three lists, two reports");
    send(&host, Command::LeaveScans);

    let key = ObjectKey {
        kind: Kind::Resource(ResourceId::of("apps", "deployments")),
        namespace: Some("payments".to_string()),
        name: "api".to_string(),
    };
    send(&host, Command::AskWorkloadScans { key: Some(key) });
    let scans = tab(&host);
    let [container] = scans.containers.as_slice() else {
        panic!("one container: {scans:?}");
    };
    let ContainerFinding::Read(flaws) = &container.finding else {
        panic!("{container:?}");
    };
    assert_eq!(flaws.flaws[0].severity, FlawSeverity::Critical);
    assert_eq!(scans.rules[0].message, "probes are required");
    assert_eq!(asked(&server).len(), 2 * 5, "those of its namespace");
    host.shutdown().expect("host stops");
}

/// X2: Trivy masks what it found, and the app does not count on it. Every way to an object is
/// tried with the kind in hand: the list of the kinds, the table, the detail, its YAML, the
/// edit, the delete, the palette, the comparison, the page and the tab. The tools of the
/// assistant have their own test (`assistant_tests`).
#[test]
fn no_way_leads_to_the_reports_of_the_secrets_found() {
    let server = cluster();
    let secret = json!({
        "kind": "ExposedSecretReport", "apiVersion": "aquasecurity.github.io/v1alpha1",
        "metadata": {"name": "found", "namespace": "payments", "uid": "u1",
                     "resourceVersion": "7"},
        "report": {"secrets": [{"category": "AWS", "match": MATCH, "ruleID": "aws"}]},
    });
    for path in [
        format!("{TRIVY}/exposedsecretreports"),
        format!("{TRIVY}/namespaces/payments/exposedsecretreports"),
        format!("{TRIVY}/namespaces/payments/exposedsecretreports/found"),
        format!("{TRIVY}/clusterexposedsecretreports"),
        format!("{TRIVY}/clusterexposedsecretreports/found"),
    ] {
        server.always(
            RouteMatch::get(&path),
            FakeResponse::json(200, &secret.to_string()),
        );
    }
    let fixture = Fixture::new();
    let host = connected(&fixture, &server);
    let kinds = served(&host.kinds());
    assert!(
        kinds
            .kinds
            .iter()
            .any(|kind| kind.name == "VulnerabilityReport"),
        "the others are offered"
    );
    assert!(
        kinds
            .kinds
            .iter()
            .all(|kind| !kind.name.contains("Secret") || kind.group != TRIVY_GROUP),
        "the kind is offered"
    );

    host.palette().set_wanted(true);
    let mut seen: Vec<EventMessage> = Vec::new();
    for (plural, namespace) in [
        ("exposedsecretreports", Some("payments")),
        ("clusterexposedsecretreports", None),
    ] {
        let id = ResourceId::of(TRIVY_GROUP, plural);
        let key = ObjectKey {
            kind: Kind::Resource(id),
            namespace: namespace.map(str::to_string),
            name: "found".to_string(),
        };
        send(&host, Command::OpenKind { kind: id });
        send(&host, Command::OpenDetail { key: key.clone() });
        send(&host, Command::RequestYaml { key: key.clone() });
        let answered =
            |event: &Event| matches!(event, Event::YamlReady { .. } | Event::YamlFailed { .. });
        let yaml = next_matching(&host, &mut seen, answered);
        assert!(matches!(yaml, Event::YamlFailed { .. }), "{yaml:?}");
        for command in [
            Command::ReviewEdit {
                object: key.clone(),
                draft: kd_api::EditDraft::new("kind: ExposedSecretReport\n".to_string()),
            },
            Command::RequestProtectedAction {
                action: kd_api::ProtectedAction::Delete {
                    object: key.clone(),
                },
            },
        ] {
            send(&host, command);
            let refused = next_matching(
                &host,
                &mut seen,
                super::protected_tests::is_protected_answer,
            );
            assert!(
                matches!(
                    refused,
                    Event::EditRejected { .. } | Event::ActionUnavailable { .. }
                ),
                "{refused:?}"
            );
        }
        send(&host, Command::AskWorkloadScans { key: Some(key) });
        let scans = next_matching(
            &host,
            &mut seen,
            |event| matches!(event, Event::WorkloadScansUpdated { scans } if !scans.reading),
        );
        assert!(
            matches!(&scans, Event::WorkloadScansUpdated { scans }
                if scans.containers.is_empty() && scans.rules.is_empty()),
            "{scans:?}"
        );
        send(&host, Command::CloseDetail);
        send(&host, Command::CloseKind);
    }
    let namespaces = Vec::new();
    send(&host, Command::AskScans { namespaces });
    page(&host);

    let place = |namespace: &str| ComparedPlace {
        context: None,
        namespace: namespace.to_string(),
    };
    let request = CompareRequest::Ask {
        left: "payments".to_string(),
        right: place("web"),
    };
    send(&host, Command::Compare { request });
    next_matching(
        &host,
        &mut seen,
        |event| matches!(event, Event::CompareUpdated { report } if !report.reading),
    );

    let sent = asked(&server);
    assert!(!sent.is_empty());
    assert!(
        sent.iter().all(|path| !path.contains("secretreport")),
        "{sent:?}"
    );
    let index = host.palette().load();
    assert!(!format!("{index:?}").contains("found"));
    for message in &seen {
        assert!(!format!("{message:?}").contains(MATCH));
    }
    host.shutdown().expect("host stops");
}
