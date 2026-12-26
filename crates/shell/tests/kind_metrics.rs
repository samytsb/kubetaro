//! The usage of a real cluster: metrics-server for now, a plain Prometheus for the past and
//! for the page that compares what the workloads ask for with what they used.
//!
//! The Prometheus starts with a week of measures of two Pods that never ran
//! (`tests/kind/tools/prometheus.yaml`): what the page must find is known before it is asked.
//!
//! Opt-in: `KD_IT_KIND=1 KD_IT_TOOLS=metrics` after `tests/kind/it.sh up` and
//! `KD_IT_PULL=1 tests/kind/tools.sh metrics` (see `kind_support`).

mod kind_support;

use kd_api::overview::OverviewRange;
use kd_api::sizing::{SizingReason, SizingReport, SizingVerdict, WorkloadSizing};
use kd_api::usage::UsageState;
use kd_api::usage_history::{HistoryState, PrometheusSearch, PrometheusTarget};
use kd_api::{Command, Event, Kind, ObjectKey};
use kind_support::drive::{LONG, Session, apply, deployment, field, namespace, until, wants};

/// The namespace of the two Pods of the invented week.
const NS: &str = "kd-it-usage";

fn prometheus() -> PrometheusTarget {
    PrometheusTarget::parse("kd-it-monitoring/prometheus:9090").expect("a Service")
}

#[test]
fn the_usage_comes_from_metrics_server() {
    if !wants("the_usage_comes_from_metrics_server", "metrics") {
        return;
    }
    let ns = "kd-it-usage-now";
    namespace(ns);
    apply(&format!(
        "apiVersion: v1\n\
         kind: Pod\n\
         metadata: {{name: busy, namespace: {ns}}}\n\
         spec:\n\
         \x20 terminationGracePeriodSeconds: 0\n\
         \x20 containers:\n\
         \x20   - name: busy\n\
         \x20     image: __IMAGE__\n\
         \x20     command: [sh, -c, 'while :; do :; done']\n\
         \x20     resources: {{requests: {{cpu: 50m, memory: 16Mi}}, limits: {{cpu: 100m, memory: 64Mi}}}}\n"
    ));
    let session = Session::start();
    let usage = session.host.usage();
    let busy = ObjectKey::namespaced(Kind::Pod, ns, "busy");
    // Its loop takes the 100 millicores of its limit.
    let cpu = until("the CPU of the Pod", LONG, || {
        let snapshot = usage.load();
        // Discovery is asked once per session: nothing would come after this.
        assert_ne!(snapshot.pods_state, UsageState::NotServed);
        let cpu = snapshot.pods.get(&busy)?.points.last()?.used.cpu_milli;
        (cpu >= 50).then_some(cpu)
    });
    assert!(cpu <= 200, "{cpu} millicores for a limit of 100");
    let snapshot = usage.load();
    assert_eq!(snapshot.pods_state, UsageState::Ready);
    assert_eq!(snapshot.nodes_state, UsageState::Ready);
    assert_eq!(snapshot.nodes.len(), 1, "the node of the cluster");
    session.end(&[]);
}

/// The answer of the page, once it read everything.
fn sizing(session: &mut Session, ask: Command) -> Box<SizingReport> {
    session.send(ask);
    let answer = session.next("the comparison", LONG, |event| {
        matches!(event, Event::SizingUpdated { report }
            if report.reading.is_none() && (report.read_at.is_some() || report.failed.is_some()))
    });
    let Event::SizingUpdated { report } = answer else {
        unreachable!("matched above");
    };
    assert_eq!(report.failed, None);
    assert_eq!(report.gaps, []);
    report
}

fn workload<'a>(report: &'a SizingReport, name: &str) -> &'a WorkloadSizing {
    let mut workloads = report.workloads.iter();
    let found = workloads.find(|workload| workload.key == deployment(NS, name));
    found.unwrap_or_else(|| panic!("no {name} in {:#?}", report.workloads))
}

#[test]
fn the_past_and_the_right_sizing_come_from_prometheus() {
    let test = "the_past_and_the_right_sizing_come_from_prometheus";
    if !wants(test, "metrics") {
        return;
    }
    namespace(NS);
    for (name, requests, limits) in [
        ("tight", "{cpu: 100m, memory: 64Mi}", "{memory: 512Mi}"),
        ("roomy", "{cpu: 500m, memory: 512Mi}", "{}"),
        ("unseen", "{cpu: 10m, memory: 16Mi}", "{}"),
    ] {
        apply(&format!(
            "apiVersion: apps/v1\n\
             kind: Deployment\n\
             metadata: {{name: {name}, namespace: {NS}}}\n\
             spec:\n\
             \x20 selector: {{matchLabels: {{app: {name}}}}}\n\
             \x20 template:\n\
             \x20   metadata: {{labels: {{app: {name}}}}}\n\
             \x20   spec:\n\
             \x20     terminationGracePeriodSeconds: 0\n\
             \x20     containers:\n\
             \x20       - name: {name}\n\
             \x20         image: __IMAGE__\n\
             \x20         command: [sleep, '86400']\n\
             \x20         resources: {{requests: {requests}, limits: {limits}}}\n"
        ));
    }
    for name in ["tight", "roomy", "unseen"] {
        until(name, LONG, || {
            let ready = field(NS, &format!("deployment/{name}"), "{.status.readyReplicas}");
            (ready == "1").then_some(())
        });
    }
    let mut session = Session::start();

    // Found among the Services.
    session.send(Command::FindPrometheus);
    let found = session.next("the Services", LONG, |event| {
        matches!(event, Event::PrometheusFound { search }
            if *search != PrometheusSearch::Searching)
    });
    let Event::PrometheusFound {
        search: PrometheusSearch::Found { targets },
    } = found
    else {
        panic!("{found:?}");
    };
    assert!(targets.contains(&prometheus()), "{targets:?}");

    // What they ask for beside their week.
    let ask = Command::AskSizing {
        prometheus: prometheus(),
        namespaces: vec![NS.to_string()],
    };
    let report = sizing(&mut session, ask);
    assert_eq!(report.target, prometheus());
    let tight = workload(&report, "tight");
    assert_eq!(tight.verdict, SizingVerdict::Raise, "{tight:#?}");
    let reasons: Vec<SizingReason> = tight.reasons().iter().map(|(why, _)| *why).collect();
    assert_eq!(
        reasons,
        [
            SizingReason::MemoryOverRequest,
            SizingReason::CpuOverRequest
        ]
    );
    let container = &tight.containers[0];
    assert!(container.is_known(), "{container:#?}");
    assert_eq!(container.memory.new_request, Some(384));
    assert_eq!(container.cpu.new_request, Some(200));
    let roomy = workload(&report, "roomy");
    assert_eq!(roomy.verdict, SizingVerdict::Lower, "{roomy:#?}");
    let container = &roomy.containers[0];
    assert_eq!(container.memory.new_request, Some(128));
    assert_eq!(container.cpu.new_request, Some(20));
    let unseen = workload(&report, "unseen");
    assert_eq!(unseen.verdict, SizingVerdict::Unseen, "{unseen:#?}");

    // The YAML to copy.
    session.send(Command::UnfoldSizing {
        key: Some(deployment(NS, "tight")),
    });
    let open = session.next("the YAML", LONG, |event| {
        matches!(event, Event::SizingUpdated { report }
            if report.open.as_ref().is_some_and(|open| !open.reading))
    });
    let Event::SizingUpdated { report } = open else {
        unreachable!("matched above");
    };
    let open = report.open.expect("matched above");
    assert_eq!(open.failed, None);
    let changed: Vec<&str> = open
        .yaml
        .iter()
        .filter(|line| line.changed)
        .map(|line| line.text.trim())
        .collect();
    assert!(
        changed.iter().any(|line| line.contains("384Mi")),
        "{:#?}",
        open.yaml
    );
    session.send(Command::LeaveSizing);

    // The curve of a week.
    session.send(Command::ShowUsageHistory {
        key: deployment(NS, "tight"),
        range: OverviewRange::Week,
        prometheus: prometheus(),
    });
    let read = session.next("the curves", LONG, |event| {
        matches!(event, Event::UsageHistoryUpdated { history, .. }
            if *history != HistoryState::Reading)
    });
    let Event::UsageHistoryUpdated {
        history: HistoryState::Read { history },
        ..
    } = read
    else {
        panic!("{read:?}");
    };
    let at_300 = history
        .points
        .iter()
        .filter(|point| point.memory_mib == Some(300))
        .count();
    assert!(at_300 > history.points.len() / 2, "{history:?}");
    session.send(Command::HideUsageHistory);
    session.end(&[]);
}
