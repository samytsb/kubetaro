//! The reports of a real Trivy Operator about a small old image: the image and its flaws on
//! the page of the scans, the checks of the configuration, and both in the tab of the
//! workload. What Trivy says of the secrets it finds in an image is never read.
//!
//! The flaws change with the database Trivy downloads: these tests say what must be there for
//! an image of 2023, not how many.
//!
//! Opt-in: `KD_IT_KIND=1 KD_IT_TOOLS=trivy` after `tests/kind/it.sh up` and
//! `KD_IT_PULL=1 tests/kind/tools.sh trivy` (see `kind_support`).

mod kind_support;

use kd_api::ObjectKey;
use kd_api::scans::{ContainerFinding, FlawPlace, RuleOutcome, RuleSource};
use kind_support::drive::{LONG, Session, apply, deployment, namespace, pin, until, wants};
use kind_support::{kubectl, kubectl_count};
use serde_json::json;

/// What stands for a secret somebody left in an image.
const WITNESS: &str = "kd-it-witness-exposed-secret-5a77";

const VULNERABILITIES: &str = "vulnerabilityreports.aquasecurity.github.io";
const CHECKS: &str = "configauditreports.aquasecurity.github.io";
const EXPOSED: &str = "exposedsecretreports.aquasecurity.github.io";

/// A Deployment of `image`, with nothing that restricts its container.
fn sleeper(ns: &str, name: &str, image: &str) -> ObjectKey {
    let workload = json!({
        "apiVersion": "apps/v1",
        "kind": "Deployment",
        "metadata": {"name": name, "namespace": ns},
        "spec": {
            "selector": {"matchLabels": {"app": name}},
            "template": {
                "metadata": {"labels": {"app": name}},
                "spec": {
                    "terminationGracePeriodSeconds": 0,
                    "containers": [{
                        "name": "main",
                        "image": image,
                        "command": ["sleep", "86400"],
                    }],
                },
            },
        },
    });
    apply(&workload.to_string());
    deployment(ns, name)
}

/// The report Trivy Operator writes when it finds a secret in an image, for the workload
/// `owner` of the reports of the real one.
fn exposed_secret(ns: &str, owner: &str) -> String {
    json!({
        "apiVersion": "aquasecurity.github.io/v1alpha1",
        "kind": "ExposedSecretReport",
        "metadata": {
            "name": "replicaset-by-hand",
            "namespace": ns,
            "labels": {
                "trivy-operator.container.name": "main",
                "trivy-operator.resource.kind": "ReplicaSet",
                "trivy-operator.resource.name": owner,
                "trivy-operator.resource.namespace": ns,
            },
        },
        "report": {
            "artifact": {"repository": "library/alpine", "tag": "3.18.0"},
            "registry": {"server": "index.docker.io"},
            "scanner": {"name": "Trivy", "vendor": "Aqua Security", "version": "0.77.0"},
            "summary": {
                "criticalCount": 1, "highCount": 0, "mediumCount": 0, "lowCount": 0,
            },
            "updateTimestamp": "2026-12-26T00:00:00Z",
            "secrets": [{
                "category": "kd-it",
                "match": format!("PASSWORD={WITNESS}"),
                "ruleID": "kd-it-by-hand",
                "severity": "CRITICAL",
                "target": format!("/etc/{WITNESS}"),
                "title": format!("A password: {WITNESS}"),
            }],
        },
    })
    .to_string()
}

#[test]
fn the_flaws_of_an_image_and_the_checks_of_its_workload() {
    let test = "the_flaws_of_an_image_and_the_checks_of_its_workload";
    if !wants(test, "trivy") {
        return;
    }
    let ns = "kd-it-trivy";
    namespace(ns);
    let image = pin("ALPINE_IMAGE");
    let api = sleeper(ns, "api", &image);
    // The first scan downloads the database of the flaws.
    for (what, reports) in [
        ("the report of the image", VULNERABILITIES),
        ("the report of the checks", CHECKS),
        ("the report of the secrets", EXPOSED),
    ] {
        until(what, LONG * 2, || {
            (kubectl_count(reports, Some(ns)) > 0).then_some(())
        });
    }
    let path = "jsonpath={.items[0].metadata.name}";
    let owner = kubectl(&["-n", ns, "get", "replicasets", "-o", path]);
    apply(&exposed_secret(ns, &owner));

    let mut session = Session::start();
    let report = session.scans_page(ns, |report| {
        report.images.iter().any(|image| image.counts.is_some())
            && report
                .rules
                .iter()
                .any(|rule| rule.source == RuleSource::Trivy)
    });
    assert!(report.tools.images && report.tools.checks && !report.tools.policies);
    assert!(report.gaps.is_empty() && report.rules_lost.is_none() && !report.blind);
    assert_eq!((report.images_total, report.idle), (1, 0), "{report:#?}");
    let scan = &report.images[0];
    assert_eq!(scan.image, image);
    let counts = scan.counts.expect("its flaws");
    assert!(counts.serious() > 0, "{counts:?}");
    assert_eq!((scan.doubt, scan.unreadable), (None, None));
    assert!(scan.scanned_at.is_some());
    let [run] = scan.runs.as_slice() else {
        panic!("{:#?}", scan.runs);
    };
    assert_eq!(
        (run.kind.as_str(), run.key.as_ref()),
        ("Deployment", Some(&api))
    );
    assert_eq!(run.containers, ["main"]);
    let fixes = scan.fixes.as_ref().expect("its whole report");
    assert_eq!(fixes.counts, counts);
    assert!(
        fixes.system.name.starts_with("alpine 3.18"),
        "{:?}",
        fixes.system
    );
    // Every flaw found there is one of its packages, and Alpine fixed the serious ones.
    let update = fixes.updates.first().expect("a package to update");
    // The operator only says which kind of package it is when it is asked to
    // (`trivy.additionalVulnerabilityReportFields`): the app says that it does not know.
    assert_eq!(update.place, FlawPlace::Unknown);
    assert!(!update.installed.is_empty() && !update.fixed.is_empty());
    assert!(update.worst.id.starts_with("CVE-"), "{update:#?}");
    assert!(update.worst.link.is_some(), "{update:#?}");

    // A container that nothing restricts breaks some checks.
    assert!(
        report
            .rules
            .iter()
            .all(|rule| rule.source == RuleSource::Trivy)
    );
    let rule = &report.rules[0];
    assert!(rule.policy.starts_with("AVD-KSV-"), "{rule:#?}");
    assert!(!rule.title.is_empty());
    assert_eq!((rule.outcome, rule.total), (RuleOutcome::Fail, 1));
    assert_eq!(rule.objects[0].key.as_ref(), Some(&api), "{rule:#?}");

    // The tab of the workload.
    let scans = session.scans_tab(&api, |scans| scans.found.images && scans.found.checks);
    assert!(scans.gaps.is_empty());
    assert!(!scans.rules.is_empty() && scans.ruled_at.is_some());
    let [container] = scans.containers.as_slice() else {
        panic!("{:#?}", scans.containers);
    };
    assert_eq!(
        (container.name.as_str(), &container.image),
        ("main", &image)
    );
    let ContainerFinding::Read(flaws) = &container.finding else {
        panic!("{container:#?}");
    };
    assert_eq!((flaws.doubt, flaws.scanned.as_deref()), (None, None));
    assert_eq!(flaws.counts, counts);
    assert!(flaws.fixable.serious() > 0);
    assert!(!flaws.flaws.is_empty());

    // The report of the secrets was there all along, about this very workload.
    assert!(kubectl_count(EXPOSED, Some(ns)) >= 2);
    session.end(&[WITNESS]);
}

#[test]
fn an_image_nobody_scanned_has_no_numbers() {
    let test = "an_image_nobody_scanned_has_no_numbers";
    if !wants(test, "trivy") {
        return;
    }
    // Its registry does not exist: neither the kubelet nor Trivy can read it.
    let ns = "kd-it-trivy-unknown";
    namespace(ns);
    let image = "kd-it.invalid/shop/api:1.0";
    let api = sleeper(ns, "api", image);
    let mut session = Session::start();
    let report = session.scans_page(ns, |report| !report.images.is_empty());
    let [scan] = report.images.as_slice() else {
        panic!("{:#?}", report.images);
    };
    assert_eq!((scan.image.as_str(), scan.counts), (image, None));
    assert_eq!(scan.workloads, 1);
    let scans = session.scans_tab(&api, |scans| !scans.containers.is_empty());
    assert_eq!(scans.containers[0].finding, ContainerFinding::Unscanned);
    assert!(!scans.found.images);
    session.end(&[]);
}
