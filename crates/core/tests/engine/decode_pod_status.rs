//! Golden Status test against `kubectl get pods`.
//!
//! Every Pod of `tests/fixtures/pods/status/` is decoded with `decode_pod`, then the
//! READY, STATUS and RESTARTS columns computed by `model::display_status` are compared
//! with what `kubectl get pods` prints, written in `golden.txt`. The severity used by the
//! default sort is checked for every fixture too.

use std::collections::BTreeSet;

use crate::common;
use kd_api::rows::Severity;
use kd_api::view::ListView;
use kd_api::{Kind, ObjectKey};
use kd_core::decode_pod::decode_pod;
use kd_core::model::{Interner, Pod, display_status};
use kd_core::overview::{PodClass, pod_class};
use kd_core::table::{TableRow, pod_row};

const STATUS_DIR: &str = "pods/status";
const GOLDEN: &str = "pods/status/golden.txt";

/// The severity expected for each fixture of the status folder.
const EXPECTED_SEVERITY: &[(&str, Severity)] = &[
    ("running", Severity::Healthy),
    ("running-not-ready", Severity::Warning),
    ("pending-unscheduled", Severity::Progressing),
    ("scheduling-gated", Severity::Progressing),
    ("container-creating", Severity::Progressing),
    ("crash-loop-back-off", Severity::Failing),
    ("create-container-config-error", Severity::Failing),
    ("image-pull-back-off", Severity::Failing),
    ("err-image-pull", Severity::Failing),
    ("completed", Severity::Healthy),
    ("error", Severity::Failing),
    ("oom-killed", Severity::Failing),
    ("exit-code", Severity::Failing),
    ("signal", Severity::Failing),
    ("terminating", Severity::Progressing),
    ("terminating-succeeded", Severity::Progressing),
    ("node-lost", Severity::Unknown),
    ("evicted", Severity::Failing),
    ("evicted-container-status-unknown", Severity::Failing),
    ("out-of-cpu", Severity::Failing),
    ("admission-sysctl-forbidden", Severity::Failing),
    ("unknown-phase", Severity::Unknown),
    ("completed-not-ready", Severity::Warning),
    ("first-container-wins", Severity::Failing),
    ("restarts-summed", Severity::Healthy),
    ("init-running", Severity::Progressing),
    ("init-crash-loop-back-off", Severity::Failing),
    ("init-error", Severity::Failing),
    ("init-exit-code", Severity::Failing),
    ("init-signal", Severity::Failing),
    ("init-create-container-config-error", Severity::Failing),
    ("pod-initializing", Severity::Progressing),
    ("terminating-init", Severity::Progressing),
    ("init-restart-then-running", Severity::Healthy),
    ("sidecar-running", Severity::Healthy),
    ("sidecar-starting", Severity::Progressing),
    ("sidecar-then-init-running", Severity::Progressing),
    ("sidecar-restarts-running", Severity::Healthy),
    ("sidecar-crash-loop", Severity::Failing),
];

/// A Pod that is being deleted and whose containers have ended: kubectl prints the word of the
/// container, the app says that it is terminating.
const ENDED_AND_KEPT: &str = "terminating-succeeded";

/// One row of `kubectl get pods`, without AGE.
#[derive(Debug, PartialEq, Eq)]
struct KubectlRow {
    name: String,
    ready: String,
    status: String,
    restarts: String,
}

/// Reads the golden file: comment lines start with `#`, the header with `NAME`.
fn read_golden() -> Vec<KubectlRow> {
    let text = common::read_fixture(GOLDEN);
    let mut rows = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("NAME") {
            continue;
        }
        let columns: Vec<&str> = line.split_whitespace().collect();
        assert_eq!(columns.len(), 4, "{GOLDEN}: bad line {line:?}");
        rows.push(KubectlRow {
            name: columns[0].to_string(),
            ready: columns[1].to_string(),
            status: columns[2].to_string(),
            restarts: columns[3].to_string(),
        });
    }
    rows
}

/// The names of the `.yaml` fixtures of the status folder.
fn fixture_names() -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for entry in std::fs::read_dir(common::fixture_path(STATUS_DIR)).expect("status folder") {
        let file_name = entry
            .expect("folder entry")
            .file_name()
            .into_string()
            .expect("UTF-8 file name");
        if let Some(name) = file_name.strip_suffix(".yaml") {
            names.insert(name.to_string());
        }
    }
    names
}

/// Decodes the fixture `<name>.yaml` of the status folder.
fn decode_status_fixture(name: &str) -> Pod {
    let json = common::fixture_as_json(&format!("{STATUS_DIR}/{name}.yaml"));
    let mut interner = Interner::new();
    let pod = decode_pod(&json, &mut interner).unwrap_or_else(|error| panic!("{name}: {error}"));
    assert_eq!(
        pod.meta.name.as_str(),
        name,
        "metadata.name must be the file name"
    );
    pod
}

/// What the core computes for a fixture, in the form `kubectl get pods` prints.
fn computed_row(name: &str) -> KubectlRow {
    let status = display_status(&decode_status_fixture(name));
    KubectlRow {
        name: name.to_string(),
        ready: format!("{}/{}", status.ready.ready, status.ready.total),
        status: status.status,
        restarts: status.restarts.to_string(),
    }
}

#[test]
fn status_matches_kubectl_get_pods() {
    let golden = read_golden();
    assert!(golden.len() >= 20, "at least 20 golden cases");
    // Compare every row first, so that one run shows every failing case.
    let mut differences = Vec::new();
    for expected in golden {
        let mut computed = computed_row(&expected.name);
        if expected.name == ENDED_AND_KEPT {
            assert_eq!(computed.status, "Terminating");
            computed.status.clone_from(&expected.status);
        }
        if computed != expected {
            differences.push(format!(
                "{}: kubectl {expected:?}, core {computed:?}",
                expected.name
            ));
        }
    }
    assert!(differences.is_empty(), "\n{}", differences.join("\n"));
}

#[test]
fn every_status_fixture_has_a_golden_row() {
    let golden_names: BTreeSet<String> = read_golden().into_iter().map(|row| row.name).collect();
    assert_eq!(fixture_names(), golden_names);
}

#[test]
fn severity_of_every_fixture() {
    let mut differences = Vec::new();
    for (name, expected) in EXPECTED_SEVERITY {
        let computed = display_status(&decode_status_fixture(name)).severity;
        if computed != *expected {
            differences.push(format!("{name}: expected {expected:?}, core {computed:?}"));
        }
    }
    assert!(differences.is_empty(), "\n{}", differences.join("\n"));

    let table_names: BTreeSet<String> = EXPECTED_SEVERITY
        .iter()
        .map(|(name, _)| name.to_string())
        .collect();
    assert_eq!(fixture_names(), table_names, "one severity per fixture");
}

#[test]
fn last_restart_is_the_latest_finished_at() {
    // 2026-11-14T09:12:30Z and 2026-11-14T09:15:00Z.
    let crash_loop = display_status(&decode_status_fixture("crash-loop-back-off"));
    assert_eq!(crash_loop.last_restart_at, Some(1_794_647_550_000));
    let summed = display_status(&decode_status_fixture("restarts-summed"));
    assert_eq!(summed.last_restart_at, Some(1_794_647_700_000));
    let never_restarted = display_status(&decode_status_fixture("running"));
    assert_eq!(never_restarted.last_restart_at, None);
}

#[test]
fn last_restart_follows_the_restarts_kubectl_counts() {
    // The sidecar restarted last (09:15:00), after the regular container (09:12:30).
    let sidecar = display_status(&decode_status_fixture("sidecar-restarts-running"));
    assert_eq!(sidecar.last_restart_at, Some(1_794_647_700_000));
    // The crashing sidecar restarted at 09:12:30.
    let crashing = display_status(&decode_status_fixture("sidecar-crash-loop"));
    assert_eq!(crashing.last_restart_at, Some(1_794_647_550_000));
    // Once the Pod is initialized, the restart of a completed init container is left
    // out: no count, no date.
    let init_done = display_status(&decode_status_fixture("init-restart-then-running"));
    assert_eq!(init_done.restarts, 0);
    assert_eq!(init_done.last_restart_at, None);
}

#[test]
fn deletion_timestamp_is_decoded() {
    // 2026-11-14T09:20:00Z.
    let pod = decode_status_fixture("terminating");
    assert_eq!(pod.meta.deleted_at, Some(1_794_648_000_000));
    assert_eq!(decode_status_fixture("running").meta.deleted_at, None);
}

/// The overview and the list it opens count the same Pods "en attente": those that start or
/// wait, never one that goes away.
#[test]
fn the_overview_and_the_list_agree_on_the_pending_pods() {
    let mut pending = Vec::new();
    for name in fixture_names() {
        let pod = decode_status_fixture(&name);
        let row = pod_row(&ObjectKey::namespaced(Kind::Pod, "shop", &name), &pod);
        let class = pod_class(&row.status, row.severity, pod.phase.as_ref());
        let listed = row.view_marks().contains(ListView::Pending);
        assert_eq!(class == PodClass::Pending, listed, "{name}: {class:?}");
        if listed {
            pending.push(name);
        }
    }
    assert_eq!(
        pending,
        [
            "container-creating",
            "init-running",
            "pending-unscheduled",
            "pod-initializing",
            "scheduling-gated",
            "sidecar-starting",
            "sidecar-then-init-running",
        ]
    );
}
