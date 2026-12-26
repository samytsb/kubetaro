//! How full the volumes of the claims are, from the measures of a real kubelet kept by a real
//! Prometheus.
//!
//! The volumes that kind gives by default are folders of the node (`hostPath`), which the
//! kubelet does not measure. A `local` volume is measured: here a small disk in memory, mounted
//! in the node, which a Pod nearly fills. Its measure now is real; the days before are invented
//! (`tests/kind/tools/prometheus.yaml`), since a cluster of a test is a few minutes old.
//!
//! Opt-in: `KD_IT_KIND=1 KD_IT_TOOLS=metrics` after `tests/kind/it.sh up` and
//! `KD_IT_PULL=1 tests/kind/tools.sh metrics` (see `kind_support`).

mod kind_support;

use std::process::Command as Program;
use std::time::{SystemTime, UNIX_EPOCH};

use kd_api::issues::{IssueReason, IssueSeverity, VolumeFill};
use kd_api::overview::OverviewRange;
use kd_api::usage_history::{HistoryState, PrometheusTarget};
use kd_api::volume_usage::{Filled, Forecast, Unmeasured, VolumeLimit, VolumeUse, VolumesState};
use kd_api::{Command, Event, ObjectKey, ResourceId};
use kind_support::drive::{LONG, Session, apply, namespace, object, until, wants};
use kind_support::{STEP, kubectl};

const NS: &str = "kd-it-volumes";
const NODE: &str = "kd-it-control-plane";
const MIB: u64 = 1024 * 1024;

fn prometheus() -> PrometheusTarget {
    PrometheusTarget::parse("kd-it-monitoring/prometheus:9090").expect("a Service")
}

fn claim(name: &str) -> ObjectKey {
    object("", "persistentvolumeclaims", NS, name)
}

/// The disk in memory, the claim `data` on it, `folder` on the default class, `waiting` that
/// nobody mounts, and the Pod that writes 60 of the 64 MiB.
fn volumes() {
    let disk = "mkdir -p /var/kd-it-disk && mount -t tmpfs -o size=64m tmpfs /var/kd-it-disk";
    let mounted = Program::new("docker")
        .args(["exec", NODE, "sh", "-c", disk])
        .status()
        .expect("docker runs");
    assert!(mounted.success());
    namespace(NS);
    apply(&format!(
        "apiVersion: v1\n\
         kind: PersistentVolume\n\
         metadata: {{name: kd-it-disk}}\n\
         spec:\n\
         \x20 capacity: {{storage: 64Mi}}\n\
         \x20 accessModes: [ReadWriteOnce]\n\
         \x20 persistentVolumeReclaimPolicy: Retain\n\
         \x20 storageClassName: kd-it-local\n\
         \x20 local: {{path: /var/kd-it-disk}}\n\
         \x20 nodeAffinity:\n\
         \x20   required:\n\
         \x20     nodeSelectorTerms:\n\
         \x20       - matchExpressions:\n\
         \x20           - {{key: kubernetes.io/hostname, operator: In, values: [{NODE}]}}\n\
         ---\n\
         apiVersion: v1\n\
         kind: PersistentVolumeClaim\n\
         metadata: {{name: data, namespace: {NS}}}\n\
         spec:\n\
         \x20 accessModes: [ReadWriteOnce]\n\
         \x20 storageClassName: kd-it-local\n\
         \x20 volumeName: kd-it-disk\n\
         \x20 resources: {{requests: {{storage: 64Mi}}}}\n\
         ---\n\
         apiVersion: v1\n\
         kind: PersistentVolumeClaim\n\
         metadata: {{name: folder, namespace: {NS}}}\n\
         spec:\n\
         \x20 accessModes: [ReadWriteOnce]\n\
         \x20 resources: {{requests: {{storage: 64Mi}}}}\n\
         ---\n\
         apiVersion: v1\n\
         kind: PersistentVolumeClaim\n\
         metadata: {{name: waiting, namespace: {NS}}}\n\
         spec:\n\
         \x20 accessModes: [ReadWriteOnce]\n\
         \x20 resources: {{requests: {{storage: 64Mi}}}}\n\
         ---\n\
         apiVersion: v1\n\
         kind: Pod\n\
         metadata: {{name: writer, namespace: {NS}}}\n\
         spec:\n\
         \x20 terminationGracePeriodSeconds: 0\n\
         \x20 containers:\n\
         \x20   - name: main\n\
         \x20     image: __IMAGE__\n\
         \x20     command: [sh, -c, 'head -c 62914560 /dev/zero > /data/full; sleep 86400']\n\
         \x20     volumeMounts:\n\
         \x20       - {{name: data, mountPath: /data}}\n\
         \x20       - {{name: folder, mountPath: /folder}}\n\
         \x20 volumes:\n\
         \x20   - {{name: data, persistentVolumeClaim: {{claimName: data}}}}\n\
         \x20   - {{name: folder, persistentVolumeClaim: {{claimName: folder}}}}\n"
    ));
}

/// What the kubelet itself says of the volume of `claim`, by gauge.
fn measured(claim: &str) -> Vec<(String, String)> {
    let page = kubectl(&[
        "get",
        "--raw",
        &format!("/api/v1/nodes/{NODE}/proxy/metrics"),
    ]);
    let of = format!("persistentvolumeclaim=\"{claim}\"");
    page.lines()
        .filter(|line| line.starts_with("kubelet_volume_stats_") && line.contains(&of))
        .filter_map(|line| {
            assert!(line.contains(&format!("namespace=\"{NS}\"")), "{line}");
            let (name, value) = (line.split('{').next()?, line.rsplit(' ').next()?);
            Some((name.to_string(), value.to_string()))
        })
        .collect()
}

#[test]
fn a_volume_nearly_full_is_measured_by_the_kubelet_and_kept_by_prometheus() {
    let test = "a_volume_nearly_full_is_measured_by_the_kubelet_and_kept_by_prometheus";
    if !wants(test, "metrics") {
        return;
    }
    volumes();
    // The names the app asks the Prometheus for are the ones of the kubelet, which measures the
    // volumes once a minute.
    let gauges = until("the kubelet measures the volume", LONG, || {
        let gauges = measured("data");
        let full = |(name, value): &(String, String)| {
            name.ends_with("_used_bytes") && value.parse() == Ok((60 * MIB) as f64)
        };
        gauges.iter().any(full).then_some(gauges)
    });
    for name in [
        "used_bytes",
        "available_bytes",
        "capacity_bytes",
        "inodes",
        "inodes_used",
    ] {
        let name = format!("kubelet_volume_stats_{name}");
        assert!(gauges.iter().any(|(gauge, _)| *gauge == name), "{gauges:?}");
    }
    assert_eq!(measured("folder"), [], "a folder of the node");
    // The app asks for what was true at the last whole minute, and again after 5 minutes only:
    // it is asked once the Prometheus has a measure of that minute.
    until("the Prometheus keeps the measure", LONG, || {
        let since = SystemTime::now().duration_since(UNIX_EPOCH);
        let minute = since.expect("a clock after 1970").as_secs() / 60 * 60;
        let query = format!(
            "/api/v1/namespaces/kd-it-monitoring/services/prometheus:9090/proxy/api/v1/\
             query?query=kubelet_volume_stats_available_bytes&time={minute}"
        );
        kubectl(&["get", "--raw", &query])
            .contains("\"persistentvolumeclaim\":\"data\"")
            .then_some(())
    });

    // The detail of the claim.
    let mut session = Session::start();
    let id = ResourceId::of("", "persistentvolumeclaims");
    session.open_kind(id);
    session.send(Command::ShowVolumes {
        prometheus: prometheus(),
        namespaces: vec![NS.to_string()],
        claim: Some(claim("data")),
    });
    let pick = |event| match event {
        Event::VolumesUpdated { state, claim } => Some((state, claim)),
        _ => None,
    };
    let (state, shown) = session.answer("the volumes", pick, |(state, _)| {
        *state != VolumesState::Reading
    });
    let VolumesState::Read {
        none_measured: false,
        ..
    } = state
    else {
        panic!("{state:?}");
    };
    let shown = shown.expect("the claim asked for");
    assert_eq!(shown.key, claim("data"));
    let filled = Filled {
        used: 60 * MIB,
        total: 64 * MIB,
    };
    let Some(VolumeUse::Measured(meter)) = shown.volume else {
        panic!("{shown:?}");
    };
    assert_eq!(meter.bytes(), Some(filled));
    assert!(meter.inodes.is_some_and(|inodes| inodes.used > 0));
    assert!(meter.is_nearly_full() && !meter.shared_disk);
    // 1 MiB more each hour, 4 left.
    let Some(Forecast::In {
        hours: 3..=5,
        limit: VolumeLimit::Bytes,
        since: None,
    }) = meter.forecast
    else {
        panic!("{meter:?}");
    };

    // The list: what has no number says why.
    let list = session.host.kind_view();
    let volume = |name: &str| {
        let view = list.load();
        let mut rows = view.table.window(0, view.table.row_count());
        rows.find(|row| row.key == claim(name))?.volume
    };
    for (name, expected) in [
        ("data", VolumeUse::Measured(meter)),
        (
            "folder",
            VolumeUse::Unmeasured {
                why: Unmeasured::Silent,
            },
        ),
        (
            "waiting",
            VolumeUse::Unmeasured {
                why: Unmeasured::Unbound,
            },
        ),
    ] {
        until(name, STEP, || {
            (volume(name) == Some(expected)).then_some(())
        });
    }
    session.send(Command::HideVolumes);

    // The curve of its week, up to what is measured now.
    session.send(Command::ShowUsageHistory {
        key: claim("data"),
        range: OverviewRange::Week,
        prometheus: prometheus(),
    });
    let pick = |event| match event {
        Event::UsageHistoryUpdated { history, .. } => Some(history),
        _ => None,
    };
    let read = session.answer("the curve", pick, |read| *read != HistoryState::Reading);
    let HistoryState::Read { history } = read else {
        panic!("{read:?}");
    };
    let (first, last) = (history.volume.first(), history.volume.last());
    assert_eq!(first.map(|point| point.used), Some(4 * MIB), "{history:?}");
    assert!(
        last.is_some_and(|point| point.used > 55 * MIB),
        "{history:?}"
    );
    session.send(Command::HideUsageHistory);

    // It is a problem, whatever shows.
    session.send(Command::SubscribeIssues);
    session.send(Command::WatchVolumes {
        prometheus: Some(prometheus()),
    });
    let pick = |event| match event {
        Event::IssuesUpdated { issues } => {
            let mut open = issues.open.into_iter();
            open.find(|issue| issue.reason == IssueReason::VolumeNearlyFull)
        }
        _ => None,
    };
    let issue = session.answer("the problem", pick, |_| true);
    assert_eq!(issue.cause.key, claim("data"));
    assert_eq!(issue.severity, IssueSeverity::NeedsAttention);
    let limit = VolumeLimit::Bytes;
    assert_eq!(issue.facts.volume, Some(VolumeFill { limit, filled }));
    session.end(&[]);
}
