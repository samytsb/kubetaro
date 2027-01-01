//! The reads over the fake server, and the page and the tab made of them.

use kd_api::resources::KindList;
use kd_api::scans::*;
use kd_api::upgrade::GapWhy;
use kd_api::{Freshness, Kind, ObjectKey, ResourceId, Scope, UnixMillis};
use serde_json::{Value, json};

use super::*;
use crate::discovery::{DiscoveredResource, build_kind_list};
use crate::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use crate::model::meta::{OwnerRef, Pairs};
use crate::model::pod::{ContainerSpec, PodPhase};
use crate::model::time::parse_rfc3339_millis;
use crate::model::{Pod, State, Sym};
use crate::resources::TABLE_MEDIA_TYPE;

const TRIVY: &str = "/apis/aquasecurity.github.io/v1alpha1";
const POLICY: &str = "/apis/wgpolicyk8s.io/v1alpha2";

fn now() -> UnixMillis {
    parse_rfc3339_millis("2026-07-20T12:00:00Z").expect("a time")
}

// ---------------------------------------------------------------- the cluster

fn resource(group: &str, version: &str, plural: &str, kind: &str) -> DiscoveredResource {
    DiscoveredResource {
        group: group.to_string(),
        version: version.to_string(),
        plural: plural.to_string(),
        kind: kind.to_string(),
        namespaced: !plural.starts_with("cluster") && plural != "namespaces",
        verbs: vec!["get".to_string(), "list".to_string(), "watch".to_string()],
    }
}

/// What a cluster with these tools serves.
fn kinds(trivy: bool, policies: bool) -> KindList {
    let mut served = vec![
        resource("", "v1", "pods", "Pod"),
        resource("", "v1", "namespaces", "Namespace"),
        resource("apps", "v1", "deployments", "Deployment"),
        resource("apps", "v1", "replicasets", "ReplicaSet"),
        resource("apps", "v1", "statefulsets", "StatefulSet"),
        resource("batch", "v1", "cronjobs", "CronJob"),
        resource("batch", "v1", "jobs", "Job"),
    ];
    if trivy {
        let group = "aquasecurity.github.io";
        served.extend([
            resource(
                group,
                "v1alpha1",
                "vulnerabilityreports",
                "VulnerabilityReport",
            ),
            resource(group, "v1alpha1", "configauditreports", "ConfigAuditReport"),
            resource(
                group,
                "v1alpha1",
                "exposedsecretreports",
                "ExposedSecretReport",
            ),
        ]);
    }
    if policies {
        let group = "wgpolicyk8s.io";
        served.extend([
            resource(group, "v1alpha2", "policyreports", "PolicyReport"),
            resource(
                group,
                "v1alpha2",
                "clusterpolicyreports",
                "ClusterPolicyReport",
            ),
        ]);
    }
    build_kind_list(&served, 0)
}

/// A Pod of `owner` in `shop`, with these containers and their images.
fn pod(name: &str, owner: Option<(&str, &str)>, containers: &[(&str, &str)]) -> Pod {
    let mut pod = Pod {
        containers: containers
            .iter()
            .map(|(name, image)| ContainerSpec {
                name: Sym::new(name),
                image: Some(Sym::new(image)),
                ..ContainerSpec::default()
            })
            .collect(),
        phase: Some(PodPhase::Running),
        ..Pod::default()
    };
    pod.meta.name = Sym::new(name);
    pod.meta.namespace = Some(Sym::new("shop"));
    if let Some((kind, owner)) = owner {
        if kind == "ReplicaSet"
            && let Some((_, hash)) = owner.rsplit_once('-')
        {
            pod.meta.labels = Pairs(vec![(Sym::new("pod-template-hash"), Sym::new(hash))]);
        }
        pod.meta.owner_references = vec![OwnerRef {
            kind: Sym::new(kind),
            name: Sym::new(owner),
            uid: Default::default(),
            controller: true,
        }];
    }
    pod
}

fn state(pods: Vec<Pod>) -> State {
    let mut state = State::new();
    for pod in pods {
        state.upsert_pod(pod);
    }
    let everywhere = Scope {
        kind: Kind::Pod,
        namespace: None,
    };
    state.set_freshness(everywhere, Freshness::Live);
    state
}

const API: &str = "ghcr.io/shop/api:2.4";

/// The Deployment `api` with two Pods of its new revision, and a StatefulSet.
fn shop() -> State {
    state(vec![
        pod(
            "api-7d9f-a",
            Some(("ReplicaSet", "api-7d9f")),
            &[("app", API)],
        ),
        pod(
            "api-7d9f-b",
            Some(("ReplicaSet", "api-7d9f")),
            &[("app", API)],
        ),
        pod(
            "db-0",
            Some(("StatefulSet", "db")),
            &[("postgres", "postgres:16.3")],
        ),
    ])
}

// ---------------------------------------------------------------- the answers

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
            json!({"cells": cells, "object": {
                "kind": "PartialObjectMetadata", "metadata": metadata,
            }})
        })
        .collect();
    let body = json!({
        "kind": "Table", "metadata": {}, "columnDefinitions": columns, "rows": rows,
    });
    FakeResponse::json(200, &body.to_string())
}

const IMAGE_COLUMNS: [&str; 9] = [
    "Repository",
    "Tag",
    "Scanner",
    "Age",
    "Critical",
    "High",
    "Medium",
    "Low",
    "Unknown",
];

/// The metadata of a report of Trivy about a container of `owner`.
fn of_trivy(name: &str, owner: (&str, &str), container: &str, at: &str) -> Value {
    json!({
        "name": name, "namespace": "shop", "creationTimestamp": at,
        "labels": {"trivy-operator.container.name": container},
        "ownerReferences": [{"kind": owner.0, "name": owner.1, "controller": true}],
    })
}

fn image_row(
    name: &str,
    owner: (&str, &str),
    container: &str,
    image: (&str, &str),
    counts: [u32; 4],
) -> (Value, Value) {
    let [critical, high, medium, low] = counts;
    (
        json!([
            image.0, image.1, "Trivy", "2d", critical, high, medium, low, 0
        ]),
        of_trivy(name, owner, container, "2026-07-19T12:00:00Z"),
    )
}

fn images(rows: &[(Value, Value)]) -> FakeResponse {
    table(&IMAGE_COLUMNS, rows)
}

fn flaw(id: &str, package: &str, fixed: &str, severity: &str) -> Value {
    json!({
        "vulnerabilityID": id, "resource": package, "installedVersion": "1.0", "score": 9.8,
        "fixedVersion": fixed, "severity": severity, "title": format!("{package}: a flaw"),
        "class": "os-pkgs", "primaryLink": format!("https://avd.aquasec.com/nvd/{id}"),
        "links": ["https://evil.example"],
    })
}

fn image_report(tag: &str, flaws: &[Value]) -> FakeResponse {
    FakeResponse::json(200, &image_body(tag, flaws).to_string())
}

fn image_body(tag: &str, flaws: &[Value]) -> Value {
    json!({
        "kind": "VulnerabilityReport",
        "metadata": {"name": "r", "namespace": "shop"},
        "report": {
            "artifact": {"repository": "shop/api", "tag": tag},
            "os": {"family": "debian", "name": "12.5", "eosl": false},
            "updateTimestamp": "2026-07-19T12:00:00Z",
            "vulnerabilities": flaws,
        },
    })
}

const POLICY_COLUMNS: [&str; 8] = [
    "Kind", "Name", "Pass", "Fail", "Warn", "Error", "Skip", "Age",
];

fn policy_row(uid: &str, about: (&str, &str), fail: u32) -> (Value, Value) {
    (
        json!([about.0, about.1, 12, fail, 0, 0, 0, "2d"]),
        json!({"name": uid, "namespace": "shop", "creationTimestamp": "2026-07-19T12:00:00Z"}),
    )
}

fn policy_report(about: (&str, &str), results: &Value) -> FakeResponse {
    let body = json!({
        "kind": "PolicyReport", "metadata": {"name": "uid", "namespace": "shop"},
        "scope": {"apiVersion": "apps/v1", "kind": about.0, "name": about.1, "namespace": "shop"},
        "results": results,
    });
    FakeResponse::json(200, &body.to_string())
}

fn result(policy: &str, rule: &str, outcome: &str, message: &str) -> Value {
    json!({
        "source": "kyverno", "policy": policy, "rule": rule, "result": outcome,
        "message": message, "severity": "medium", "category": "Best Practices",
        "properties": {"value": "never shown"},
    })
}

/// A server with nothing in any list, but for `answers`.
fn server(answers: Vec<(String, FakeResponse)>) -> FakeApiServer {
    let server = FakeApiServer::new();
    let empty = || table(&[], &[]);
    for prefix in ["", "/namespaces/shop"] {
        for path in [
            format!("{TRIVY}{prefix}/vulnerabilityreports"),
            format!("{TRIVY}{prefix}/configauditreports"),
            format!("{POLICY}{prefix}/policyreports"),
        ] {
            server.always(RouteMatch::get(&path), empty());
        }
    }
    let whole = format!("{POLICY}/clusterpolicyreports");
    server.always(RouteMatch::get(&whole), empty());
    for (path, answer) in answers {
        server.always(RouteMatch::get(&path), answer);
    }
    server
}

fn paths(server: &FakeApiServer) -> Vec<String> {
    server
        .requests()
        .iter()
        .map(|request| request.path.clone())
        .collect()
}

fn deployment(name: &str) -> ObjectKey {
    ObjectKey {
        kind: Kind::Resource(ResourceId::of("apps", "deployments")),
        namespace: Some("shop".to_string()),
        name: name.to_string(),
    }
}

/// The board of what `server` lists, for what runs in `state`.
async fn board(server: &FakeApiServer, state: &State) -> (Board, Lists) {
    let served = kinds(true, true);
    let lists = read_lists(server, &ReportKinds::of(&served), &[]).await;
    assert_eq!(lists.missing, []);
    (Board::new(&lists, state, &served, &[]), lists)
}

fn page(board: &Board, wholes: &Wholes) -> ScansReport {
    board.answer(wholes, &kinds(true, true), now())
}

// ---------------------------------------------------------------- what is asked for

#[test]
fn each_page_reads_its_own_reports() {
    let both = || ReportKinds::of(&kinds(true, true));
    let images = both().about_images().tools();
    assert!(images.images && !images.checks && !images.policies);
    let rules = both().about_rules().tools();
    assert!(!rules.images && rules.checks && rules.policies);
}

#[tokio::test(start_paused = true)]
async fn nothing_is_asked_of_a_cluster_without_the_tools() {
    let server = FakeApiServer::new();
    let none = ReportKinds::of(&kinds(false, false));
    assert!(!none.tools().any());
    assert_eq!(read_lists(&server, &none, &[]).await, Lists::default());
    assert!(server.requests().is_empty());

    let only = ReportKinds::of(&kinds(false, true)).tools();
    assert_eq!(
        (only.images, only.checks, only.policies),
        (false, false, true)
    );
    assert_eq!(only, ScanTools::of(&kinds(false, true)));
}

#[tokio::test(start_paused = true)]
async fn the_lists_are_columns_and_the_secrets_found_are_never_read() {
    let server = server(Vec::new());
    let served = ReportKinds::of(&kinds(true, true));
    read_lists(&server, &served, &[]).await;
    read_lists(&server, &served, &["shop".to_string()]).await;
    assert!(server.unmatched().is_empty(), "{:?}", server.unmatched());
    // The reports of the whole cluster only with all the namespaces.
    assert_eq!(server.requests().len(), 4 + 3);
    for request in server.requests() {
        assert_eq!(request.method, http::Method::GET);
        assert_eq!(request.accept(), Some(TABLE_MEDIA_TYPE));
        assert_eq!(request.query_value("limit").as_deref(), Some("500"));
        assert!(!request.path.contains("secret"), "{}", request.path);
    }
}

#[tokio::test(start_paused = true)]
async fn the_kind_that_quotes_the_secrets_is_not_offered_and_not_fetched() {
    let served = kinds(true, true);
    assert!(
        served
            .kinds
            .iter()
            .any(|kind| kind.plural == "vulnerabilityreports")
    );
    assert!(
        served
            .kinds
            .iter()
            .all(|kind| !kind.plural.contains("secretreport"))
    );

    // Even with the kind in hand, no request leaves.
    let server = FakeApiServer::new();
    let mut kind = served
        .kinds
        .iter()
        .find(|kind| kind.plural == "vulnerabilityreports")
        .cloned()
        .expect("served");
    kind.plural = "exposedsecretreports".to_string();
    kind.id = ResourceId::of(&kind.group, &kind.plural);
    kind.kind = Kind::Resource(kind.id);
    let key = ObjectKey {
        kind: kind.kind,
        namespace: Some("shop".to_string()),
        name: "api".to_string(),
    };
    let outcome = crate::resources::fetch_object(&server, &kind, &key).await;
    assert!(matches!(
        outcome,
        crate::resources::ObjectOutcome::Failed(..)
    ));
    assert!(server.requests().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_refusal_and_a_list_too_long_are_said_and_leave_the_rest() {
    let endless = json!({
        "kind": "Table", "metadata": {"continue": "more"}, "columnDefinitions": [], "rows": [],
    });
    let server = server(vec![
        (
            format!("{TRIVY}/vulnerabilityreports"),
            FakeResponse::kube_status(403, "Forbidden", "no"),
        ),
        (
            format!("{TRIVY}/configauditreports"),
            FakeResponse::json(200, &endless.to_string()),
        ),
        (
            format!("{POLICY}/policyreports"),
            table(
                &POLICY_COLUMNS,
                &[policy_row("u1", ("Deployment", "api"), 2)],
            ),
        ),
    ]);
    let lists = read_lists(&server, &ReportKinds::of(&kinds(true, true)), &[]).await;
    let whys: Vec<GapWhy> = lists.missing.iter().map(|missing| missing.why).collect();
    assert_eq!(whys, [GapWhy::Forbidden, GapWhy::TooMuch]);
    assert_eq!(lists.rules.len(), 1);

    let said = gap(&lists.missing[0], "prod", Some("jo"));
    assert_eq!(
        said.command.as_deref(),
        Some(
            "kubectl auth can-i list vulnerabilityreports.aquasecurity.github.io \
             --all-namespaces --context=prod"
        )
    );
    assert_eq!(said.user.as_deref(), Some("jo"));
    let said = gap(&lists.missing[1], "prod", Some("jo"));
    assert_eq!((said.command, said.user), (None, None));
}

#[tokio::test(start_paused = true)]
async fn an_answer_that_is_not_the_columns_is_not_an_empty_list() {
    // A list in full, and a table that lost its counts.
    let whole = json!({"kind": "VulnerabilityReportList", "metadata": {}, "items": []});
    for answer in [
        FakeResponse::json(200, &whole.to_string()),
        table(
            &["Repository"],
            &[(json!(["shop/api"]), json!({"name": "r"}))],
        ),
    ] {
        let server = server(vec![(format!("{TRIVY}/vulnerabilityreports"), answer)]);
        let lists = read_lists(&server, &ReportKinds::of(&kinds(true, false)), &[]).await;
        assert_eq!(lists.missing.len(), 1);
        assert_eq!(lists.missing[0].why, GapWhy::Failed);
    }
}

/// An empty list was read, one that fails was not.
#[tokio::test(start_paused = true)]
async fn the_lists_say_whether_one_of_them_was_read() {
    let broken = || FakeResponse::kube_status(500, "InternalError", "etcd is gone");
    let lost = |paths: &[&str]| {
        let answers = paths.iter().map(|path| (path.to_string(), broken()));
        server(answers.collect())
    };
    let reports = [
        format!("{TRIVY}/namespaces/shop/vulnerabilityreports"),
        format!("{TRIVY}/namespaces/shop/configauditreports"),
        format!("{POLICY}/namespaces/shop/policyreports"),
    ];
    let reports = reports.each_ref().map(String::as_str);
    let served = ReportKinds::of(&kinds(true, true));
    let key = deployment("api");
    let state = shop();
    for (missing, nothing_read) in [(3, true), (2, false), (0, false)] {
        let server = lost(&reports[..missing]);
        let lists = read_lists(&server, &served, &["shop".to_string()]).await;
        assert_eq!(lists.missing.len(), missing);
        assert_eq!(lists.answered, !nothing_read, "{missing}");
        let subject = Subject::of(&state, &key, "Deployment").expect("it is in a namespace");
        let (scans, _) = read_workload(&server, &served, &subject, now()).await;
        assert_eq!(scans.nothing_read, nothing_read, "{missing}");
    }
}

// ---------------------------------------------------------------- the images

#[tokio::test(start_paused = true)]
async fn an_image_without_a_report_has_no_numbers() {
    let server = server(vec![(
        format!("{TRIVY}/vulnerabilityreports"),
        images(&[image_row(
            "r",
            ("ReplicaSet", "api-7d9f"),
            "app",
            ("shop/api", "2.4"),
            [0, 0, 0, 0],
        )]),
    )]);
    let (board, _) = board(&server, &shop()).await;
    let page = page(&board, &Wholes::default());
    let counts: Vec<(&str, Option<u32>)> = page
        .images
        .iter()
        .map(|image| {
            let total = image.counts.map(|counts| counts.total());
            (image.image.as_str(), total)
        })
        .collect();
    // Nothing found is a 0; not scanned is nothing.
    assert_eq!(counts, [(API, Some(0)), ("postgres:16.3", None)]);
    assert_eq!(page.images_total, 2);
    assert!(!page.blind);
    // The Deployment, not its ReplicaSet, and it opens.
    let run = &page.images[0].runs[0];
    assert_eq!(
        (run.kind.as_str(), run.name.as_str()),
        ("Deployment", "api")
    );
    assert_eq!(run.key, Some(deployment("api")));
    assert_eq!(run.containers, ["app"]);
}

#[tokio::test(start_paused = true)]
async fn the_reports_of_old_replica_sets_are_left_out_and_counted() {
    let old = |name: &str, set: &str| {
        image_row(
            name,
            ("ReplicaSet", set),
            "app",
            ("shop/api", "2.3"),
            [9, 9, 9, 9],
        )
    };
    let new = image_row(
        "new",
        ("ReplicaSet", "api-7d9f"),
        "app",
        ("shop/api", "2.4"),
        [1, 2, 0, 0],
    );
    let cron = image_row(
        "cron",
        ("CronJob", "clean"),
        "clean",
        ("shop/clean", "1"),
        [0, 1, 0, 0],
    );
    let job = image_row(
        "job",
        ("Job", "import"),
        "app",
        ("shop/import", "1"),
        [7, 0, 0, 0],
    );
    let server = server(vec![(
        format!("{TRIVY}/vulnerabilityreports"),
        images(&[old("a", "api-5c6b"), new, old("b", "api-66aa"), cron, job]),
    )]);
    let (board, _) = board(&server, &shop()).await;
    let page = page(&board, &Wholes::default());
    let names: Vec<&str> = page
        .images
        .iter()
        .map(|image| image.image.as_str())
        .collect();
    // The CronJob runs again without a Pod now.
    assert_eq!(names, [API, "shop/clean:1", "postgres:16.3"]);
    assert_eq!(page.idle, 3);
    assert_eq!(page.images[0].counts.expect("scanned").critical, 1);
}

#[tokio::test(start_paused = true)]
async fn a_report_about_another_image_gives_no_numbers() {
    let server = server(vec![(
        format!("{TRIVY}/vulnerabilityreports"),
        images(&[image_row(
            "db",
            ("StatefulSet", "db"),
            "postgres",
            ("library/postgres", "15.1"),
            [5, 0, 0, 0],
        )]),
    )]);
    let (board, _) = board(&server, &shop()).await;
    let page = page(&board, &Wholes::default());
    let postgres = page
        .images
        .iter()
        .find(|image| image.image.starts_with("postgres"))
        .expect("it runs");
    assert_eq!(postgres.counts, None);
    assert_eq!(postgres.doubt, Some(ScanDoubt::ImageChanged));
    assert!(board.images_to_read(&Wholes::default(), 9).is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_report_older_than_a_week_says_so_unless_it_was_written_again() {
    let (cells, mut metadata) = image_row(
        "db",
        ("StatefulSet", "db"),
        "postgres",
        ("library/postgres", "16.3"),
        [0, 1, 0, 0],
    );
    metadata["creationTimestamp"] = json!("2026-05-01T00:00:00Z");
    for (written, doubt) in [
        ("2026-07-01T00:00:00Z", Some(ScanDoubt::Old)),
        ("2026-07-18T00:00:00Z", None),
    ] {
        metadata["managedFields"] = json!([{"time": written}]);
        let server = server(vec![(
            format!("{TRIVY}/vulnerabilityreports"),
            images(&[(cells.clone(), metadata.clone())]),
        )]);
        let (board, _) = board(&server, &shop()).await;
        assert_eq!(page(&board, &Wholes::default()).images[0].doubt, doubt);
    }
}

#[tokio::test(start_paused = true)]
async fn the_worst_are_read_whole_and_say_what_a_new_version_settles() {
    let server = server(vec![
        (
            format!("{TRIVY}/vulnerabilityreports"),
            images(&[
                image_row(
                    "db",
                    ("StatefulSet", "db"),
                    "postgres",
                    ("library/postgres", "16.3"),
                    [0, 0, 8, 0],
                ),
                image_row(
                    "api",
                    ("ReplicaSet", "api-7d9f"),
                    "app",
                    ("shop/api", "2.4"),
                    [2, 1, 0, 0],
                ),
            ]),
        ),
        (
            format!("{TRIVY}/namespaces/shop/vulnerabilityreports/api"),
            image_report(
                "2.4",
                &[
                    flaw("CVE-2", "zlib", "", "CRITICAL"),
                    flaw("CVE-3", "openssl", "3.0.15", "HIGH"),
                    flaw("CVE-1", "openssl", "3.0.14", "CRITICAL"),
                ],
            ),
        ),
    ]);
    let (board, _) = board(&server, &shop()).await;
    let mut wholes = Wholes::default();
    // Only the ones with a critical or a high flaw are read by themselves.
    let next = board.images_to_read(&wholes, 20);
    assert_eq!(next.len(), 1);
    assert_eq!(board.report_of(API), next.first());
    let report = read_image(&server, &next[0]).await.expect("a report");
    wholes.images.insert(next[0].clone(), Ok(report.fixes()));
    assert!(board.images_to_read(&wholes, 20).is_empty());

    let page = page(&board, &wholes);
    assert_eq!((page.images_read.read, page.images_read.total), (1, 1));
    let api = &page.images[0];
    let fixes = api.fixes.as_ref().expect("read");
    assert_eq!(fixes.system.name, "debian 12.5");
    assert_eq!((fixes.counts.total(), fixes.fixable.total()), (3, 2));
    assert_eq!(
        fixes.updates.len(),
        1,
        "a package without a fix is no update"
    );
    let openssl = &fixes.updates[0];
    assert_eq!(openssl.fixed, ["3.0.15", "3.0.14"]);
    assert_eq!(openssl.worst.id, "CVE-1");
    assert_eq!(openssl.place, FlawPlace::System);
}

/// The first one is always seen: it settles them all.
#[test]
fn the_versions_that_settle_a_package_come_the_highest_first() {
    let flaws: Vec<Value> = ["1.36.1-r1", "1.36.1-r7", "1.9.0", "1.36.0", "1.36.1-r10"]
        .iter()
        .zip(["CRITICAL", "CRITICAL", "HIGH", "HIGH", "LOW"])
        .enumerate()
        .map(|(id, (fixed, severity))| flaw(&format!("CVE-{id}"), "busybox", fixed, severity))
        .collect();
    let body = image_body("2.4", &flaws).to_string();
    let report = wire::ImageReport::read(body.as_bytes()).expect("a report");
    assert_eq!(
        report.fixes().updates[0].fixed,
        ["1.36.1-r10", "1.36.1-r7", "1.36.1-r1", "1.36.0"]
    );
}

/// Trivy writes one version for each branch in one text, and the constraint of some tools.
#[test]
fn the_versions_of_every_branch_are_told_apart_and_a_release_is_after_its_candidates() {
    let versions = |written: &[&str]| {
        let flaws: Vec<Value> = written
            .iter()
            .enumerate()
            .map(|(id, fixed)| flaw(&format!("CVE-{id}"), "stdlib", fixed, "HIGH"))
            .collect();
        let body = image_body("2.4", &flaws).to_string();
        let report = wire::ImageReport::read(body.as_bytes()).expect("a report");
        report.fixes().updates[0].fixed.clone()
    };
    assert_eq!(
        versions(&["1.24.4", "1.23.12, 1.24.6", "1.23.12,1.24.4"]),
        ["1.24.6", "1.24.4", "1.23.12"]
    );
    assert_eq!(
        versions(&["2.0.0-rc.1", "2.0.0", "2.0.0-beta.2", "1.9.9"]),
        ["2.0.0", "2.0.0-rc.1", "2.0.0-beta.2", "1.9.9"]
    );
    assert_eq!(
        versions(&["~> 7.0.8, >= 7.0.8.7", ">= 7.1.3", "1.2.0-r1", "1.2.0"]),
        [">= 7.1.3", "~> 7.0.8, >= 7.0.8.7", "1.2.0-r1", "1.2.0"]
    );
}

#[tokio::test(start_paused = true)]
async fn without_the_pods_the_page_shows_what_the_reports_name() {
    let server = server(vec![(
        format!("{TRIVY}/vulnerabilityreports"),
        images(&[image_row(
            "old",
            ("ReplicaSet", "api-5c6b"),
            "app",
            ("shop/api", "2.3"),
            [1, 0, 0, 0],
        )]),
    )]);
    let (board, _) = board(&server, &State::new()).await;
    let page = page(&board, &Wholes::default());
    assert!(page.blind);
    assert_eq!((page.images.len(), page.idle), (1, 0));
    assert_eq!(page.images[0].image, "shop/api:2.3");
}

// ---------------------------------------------------------------- the rules

#[tokio::test(start_paused = true)]
async fn a_policy_has_the_workloads_behind_each_once() {
    let results = json!([
        result("require-limits", "autogen-check", "fail", "limits are required"),
        result("require-probes", "probes", "pass", "fine"),
        result("no-latest", "tag", "warn", "a tag that moves"),
        {"source": "Trivy ExposedSecrets", "policy": "aws-key", "result": "fail",
         "message": "AKIA_THE_KEY"},
    ]);
    let server = server(vec![
        (
            format!("{POLICY}/policyreports"),
            table(
                &POLICY_COLUMNS,
                &[
                    policy_row("dep", ("Deployment", "api"), 1),
                    policy_row("pod", ("Pod", "api-7d9f-a"), 1),
                    policy_row("gone", ("Pod", "api-5c6b-x"), 4),
                    policy_row("fine", ("StatefulSet", "db"), 0),
                ],
            ),
        ),
        (
            format!("{POLICY}/namespaces/shop/policyreports/dep"),
            policy_report(("Deployment", "api"), &results),
        ),
        (
            format!("{POLICY}/namespaces/shop/policyreports/pod"),
            policy_report(
                ("Pod", "api-7d9f-a"),
                &json!([result(
                    "require-limits",
                    "check",
                    "fail",
                    "limits are required"
                )]),
            ),
        ),
    ]);
    let (board, _) = board(&server, &shop()).await;
    let mut wholes = Wholes::default();
    // Neither the Pod that is gone, nor the one where nothing fails.
    let next = board.rules_to_read(&wholes, 100);
    assert_eq!(next.len(), 2);
    for at in next {
        let report = read_rules(&server, &at).await;
        wholes.rules.insert(at, report);
    }
    let page = page(&board, &wholes);
    assert_eq!((page.rules_read.read, page.rules_read.total), (2, 2));
    assert_eq!(page.idle, 1);
    let policies: Vec<(&str, RuleOutcome, u32)> = page
        .rules
        .iter()
        .map(|rule| (rule.policy.as_str(), rule.outcome, rule.total))
        .collect();
    assert_eq!(
        policies,
        [
            ("require-limits", RuleOutcome::Fail, 1),
            ("no-latest", RuleOutcome::Warn, 1),
        ]
    );
    let object = &page.rules[0].objects[0];
    assert_eq!(object.key, Some(deployment("api")));
    assert_eq!(object.message, "limits are required");
    assert!(!format!("{page:?}").contains("AKIA"));
    assert!(!format!("{page:?}").contains("never shown"));
    // A report that could not be read is said: without it, no rule is not good news.
    assert_eq!(page.rules_lost, None);
    for whole in wholes.rules.values_mut() {
        *whole = Err(GapWhy::Forbidden);
    }
    let page = self::page(&board, &wholes);
    assert!(page.rules.is_empty());
    let lost = page.rules_lost.expect("said");
    assert_eq!((lost.count, lost.why), (2, GapWhy::Forbidden));
}

#[tokio::test(start_paused = true)]
async fn a_message_that_quotes_a_token_does_not_show_it() {
    let quoted = "value 'eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0In0.c2lnbmF0dXJl' \u{202e}is set";
    let server = server(vec![
        (
            format!("{POLICY}/policyreports"),
            table(
                &POLICY_COLUMNS,
                &[policy_row("dep", ("Deployment", "api"), 1)],
            ),
        ),
        (
            format!("{POLICY}/namespaces/shop/policyreports/dep"),
            policy_report(
                ("Deployment", "api"),
                &json!([result("no-env-secrets", "env", "fail", quoted)]),
            ),
        ),
    ]);
    let (_, lists) = board(&server, &shop()).await;
    let report = read_rules(&server, &lists.rules[0].at).await.expect("read");
    assert_eq!(report.results[0].message, "value '[redacted]' is set");
}

// ---------------------------------------------------------------- one workload

async fn tab(server: &FakeApiServer, state: &State, key: &ObjectKey, kind: &str) -> WorkloadScans {
    let subject = Subject::of(state, key, kind).expect("it is in a namespace");
    let served = ReportKinds::of(&kinds(true, true));
    let (scans, missing) = read_workload(server, &served, &subject, now()).await;
    assert_eq!(missing, []);
    scans
}

#[tokio::test(start_paused = true)]
async fn the_tab_reads_the_reports_of_its_namespace_and_the_whole_ones_of_its_containers() {
    let list = format!("{TRIVY}/namespaces/shop");
    let server = server(vec![
        (
            format!("{list}/vulnerabilityreports"),
            images(&[
                image_row(
                    "old",
                    ("ReplicaSet", "api-5c6b"),
                    "app",
                    ("shop/api", "2.3"),
                    [9, 0, 0, 0],
                ),
                image_row(
                    "new",
                    ("ReplicaSet", "api-7d9f"),
                    "app",
                    ("shop/api", "2.4"),
                    [2, 0, 0, 0],
                ),
            ]),
        ),
        (
            format!("{list}/vulnerabilityreports/new"),
            image_report(
                "2.4",
                &[
                    flaw("CVE-2", "zlib", "", "CRITICAL"),
                    flaw("CVE-1", "openssl", "3.0.14", "CRITICAL"),
                    flaw("CVE-1", "openssl", "3.0.14", "CRITICAL"),
                ],
            ),
        ),
        (
            format!("{list}/configauditreports"),
            table(
                &["Scanner", "Age", "Critical", "High", "Medium", "Low"],
                &[(
                    json!(["Trivy", "2d", 0, 1, 0, 0]),
                    of_trivy(
                        "audit",
                        ("ReplicaSet", "api-7d9f"),
                        "",
                        "2026-07-19T12:00:00Z",
                    ),
                )],
            ),
        ),
        (
            format!("{list}/configauditreports/audit"),
            FakeResponse::json(
                200,
                &json!({
                    "kind": "ConfigAuditReport",
                    "metadata": of_trivy("audit", ("ReplicaSet", "api-7d9f"), "", "x"),
                    "report": {"checks": [
                        {"checkID": "KSV-0014", "title": "Root file system is not read-only",
                         "severity": "HIGH", "success": false, "messages": ["Container app"]},
                        {"checkID": "KSV-0001", "severity": "MEDIUM", "success": true},
                    ]},
                })
                .to_string(),
            ),
        ),
    ]);
    let mut state = shop();
    let mut starting = pod(
        "api-7d9f-c",
        Some(("ReplicaSet", "api-7d9f")),
        &[("app", API), ("proxy", "envoy:1.30")],
    );
    starting.meta.created_at = 10;
    state.upsert_pod(starting);
    let scans = tab(&server, &state, &deployment("api"), "Deployment").await;
    assert!(server.unmatched().is_empty(), "{:?}", server.unmatched());
    assert!(!paths(&server).iter().any(|path| path.ends_with("/old")));

    let [app, proxy] = scans.containers.as_slice() else {
        panic!("two containers: {:?}", scans.containers);
    };
    let ContainerFinding::Read(flaws) = &app.finding else {
        panic!("read: {:?}", app.finding);
    };
    assert_eq!((flaws.counts.critical, flaws.fixable.critical), (3, 2));
    // The one with a fix first, and the same one twice is one line.
    let lines: Vec<(&str, u32)> = flaws
        .flaws
        .iter()
        .map(|flaw| (flaw.id.as_str(), flaw.copies))
        .collect();
    assert_eq!(lines, [("CVE-1", 2), ("CVE-2", 1)]);
    assert_eq!(
        flaws.flaws[0].link.as_deref(),
        Some("https://avd.aquasec.com/nvd/CVE-1")
    );
    assert_eq!(flaws.doubt, None);
    // Not scanned is not "nothing found".
    assert_eq!(proxy.finding, ContainerFinding::Unscanned);

    assert_eq!(scans.rules.len(), 1);
    assert_eq!(scans.rules[0].policy, "KSV-0014");
    assert_eq!(scans.rules[0].source, RuleSource::Trivy);
    // No report of a policy engine: an empty list would say nothing.
    assert!(scans.found.images && scans.found.checks && !scans.found.policies);
}

#[tokio::test(start_paused = true)]
async fn the_first_column_is_the_name_of_the_report_and_not_of_its_object() {
    let uid = "0b7c1d4e-5f60-4a1b-9c2d-3e4f5a6b7c8d";
    let path = format!("{POLICY}/policyreports");
    let about = |lists: Lists| lists.rules[0].about.clone().map(|about| about.name);
    let read = async |answer: FakeResponse| {
        let server = server(vec![(path.clone(), answer)]);
        read_lists(&server, &ReportKinds::of(&kinds(false, true)), &[]).await
    };
    let row = policy_row(uid, ("Pod", "db-0"), 1);
    let lists = read(table(&POLICY_COLUMNS, &[row])).await;
    assert_eq!(about(lists).as_deref(), Some("db-0"));
    // A tool whose columns do not say what a report is about.
    let (_, metadata) = policy_row(uid, ("", ""), 1);
    let lists = read(table(
        &["Fail", "Warn", "Error"],
        &[(json!([1, 0, 0]), metadata)],
    ))
    .await;
    assert_eq!(about(lists), None);
}

#[tokio::test(start_paused = true)]
async fn a_report_for_a_whole_namespace_gives_only_what_names_the_workload() {
    let list = format!("{POLICY}/namespaces/shop/policyreports");
    let results = json!([
        {"policy": "require-limits", "result": "fail", "message": "about api",
         "resources": [{"apiVersion": "apps/v1", "kind": "Deployment", "name": "api"}]},
        {"policy": "require-limits", "result": "fail", "message": "about web",
         "resources": [{"apiVersion": "apps/v1", "kind": "Deployment", "name": "web"}]},
    ]);
    let whole = json!({
        "kind": "PolicyReport", "metadata": {"name": "polr", "namespace": "shop"},
        "results": results,
    });
    let server = server(vec![
        (
            list.clone(),
            table(&POLICY_COLUMNS, &[policy_row("polr", ("", ""), 2)]),
        ),
        (
            format!("{list}/polr"),
            FakeResponse::json(200, &whole.to_string()),
        ),
    ]);
    let scans = tab(&server, &shop(), &deployment("api"), "Deployment").await;
    let said: Vec<&str> = scans
        .rules
        .iter()
        .map(|rule| rule.message.as_str())
        .collect();
    assert_eq!(said, ["about api"]);
    assert!(scans.found.policies);
}

#[tokio::test(start_paused = true)]
async fn a_report_that_cannot_be_read_is_not_an_empty_one() {
    let list = format!("{TRIVY}/namespaces/shop/vulnerabilityreports");
    let server = server(vec![
        (
            list.clone(),
            images(&[image_row(
                "db",
                ("StatefulSet", "db"),
                "postgres",
                ("library/postgres", "16.3"),
                [1, 0, 0, 0],
            )]),
        ),
        (
            format!("{list}/db"),
            FakeResponse::kube_status(403, "Forbidden", "no"),
        ),
    ]);
    let key = ObjectKey {
        kind: Kind::Resource(ResourceId::of("apps", "statefulsets")),
        ..deployment("db")
    };
    let scans = tab(&server, &shop(), &key, "StatefulSet").await;
    assert_eq!(
        scans.containers[0].finding,
        ContainerFinding::Unreadable(GapWhy::Forbidden)
    );
}

#[tokio::test(start_paused = true)]
async fn a_cron_job_has_its_own_reports_with_or_without_a_pod() {
    let list = format!("{TRIVY}/namespaces/shop/vulnerabilityreports");
    let server = server(vec![
        (
            list.clone(),
            images(&[image_row(
                "cron",
                ("CronJob", "clean"),
                "app",
                ("shop/api", "2.4"),
                [1, 0, 0, 0],
            )]),
        ),
        (
            format!("{list}/cron"),
            image_report("2.4", &[flaw("CVE-1", "zlib", "1.3", "CRITICAL")]),
        ),
    ]);
    let key = ObjectKey {
        kind: Kind::Resource(ResourceId::of("batch", "cronjobs")),
        ..deployment("clean")
    };
    let running = pod(
        "clean-29384756-x",
        Some(("Job", "clean-29384756")),
        &[("app", API)],
    );
    for pods in [Vec::new(), vec![running]] {
        let scans = tab(&server, &state(pods), &key, "CronJob").await;
        assert_eq!(scans.containers.len(), 1);
        assert!(matches!(
            scans.containers[0].finding,
            ContainerFinding::Read(_)
        ));
    }
}

/// Argo Rollouts has a label of its own for the hash: without it, the tab would say that a
/// Rollout has no Pod, and the page would name its ReplicaSets.
#[tokio::test(start_paused = true)]
async fn a_rollout_has_the_reports_of_its_replica_sets() {
    let made = |name: &str, set: &str, image: &str| {
        let mut pod = pod(name, Some(("ReplicaSet", set)), &[("app", image)]);
        let hash = set.rsplit_once('-').expect("a hash").1;
        pod.meta.labels = Pairs(vec![(
            Sym::new("rollouts-pod-template-hash"),
            Sym::new(hash),
        )]);
        pod
    };
    // In the middle of a canary: two versions run.
    let state = state(vec![
        made("api-66d4-x", "api-66d4", "shop/api:2.4"),
        made("api-9b8c-x", "api-9b8c", "shop/api:2.5"),
    ]);
    let row = |name: &str, set: &str, tag: &str| {
        let owner = ("ReplicaSet", set);
        image_row(name, owner, "app", ("shop/api", tag), [1, 0, 0, 0])
    };
    let rows = [
        row("stable", "api-66d4", "2.4"),
        row("canary", "api-9b8c", "2.5"),
    ];
    let own = format!("{TRIVY}/namespaces/shop/vulnerabilityreports");
    let policies = format!("{POLICY}/namespaces/shop/policyreports");
    let server = server(vec![
        (format!("{TRIVY}/vulnerabilityreports"), images(&rows)),
        (own.clone(), images(&rows)),
        (
            format!("{own}/canary"),
            image_report("2.5", &[flaw("CVE-1", "zlib", "1.3", "CRITICAL")]),
        ),
        (
            policies.clone(),
            table(
                &POLICY_COLUMNS,
                &[policy_row("p", ("Pod", "api-9b8c-x"), 1)],
            ),
        ),
        (
            format!("{policies}/p"),
            policy_report(
                ("Pod", "api-9b8c-x"),
                &json!([result("probes", "readiness", "fail", "probes are required")]),
            ),
        ),
    ]);

    let (board, _) = board(&server, &state).await;
    let page = page(&board, &Wholes::default());
    assert_eq!((page.images.len(), page.idle), (2, 0));
    for image in &page.images {
        assert_eq!(image.workloads, 1);
        let run = &image.runs[0];
        assert_eq!((run.kind.as_str(), run.name.as_str()), ("Rollout", "api"));
    }

    let key = ObjectKey {
        kind: Kind::Resource(ResourceId::of("argoproj.io", "rollouts")),
        ..deployment("api")
    };
    let scans = tab(&server, &state, &key, "Rollout").await;
    assert_eq!(scans.containers.len(), 1);
    assert_eq!(scans.containers[0].image, "shop/api:2.5", "its newest Pod");
    assert!(matches!(
        scans.containers[0].finding,
        ContainerFinding::Read(_)
    ));
    assert_eq!(scans.rules.len(), 1);
}
