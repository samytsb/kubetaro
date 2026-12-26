//! The request for the volumes on the fake API server, and what each kind of driver makes the
//! kubelet say. Every test has a deadline: none waits for real time (`start_paused`).

use kd_api::Kind;
use kd_api::resources::ResourceId;
use kd_api::volume_usage::NEARLY_FULL_PERMILLE;
use serde_json::json;

use super::*;
use crate::live::fake::{FakeApiServer, FakeResponse, RouteMatch};

const NOW: UnixMillis = 1_794_681_061_234;
/// The last instant asked for, in seconds: the whole minute before [`NOW`].
const END: i64 = 1_794_681_060;
const HOUR: i64 = 3_600;
const GI: u64 = 1 << 30;
const PATH: &str =
    "/api/v1/namespaces/monitoring/services/prometheus-operated:9090/proxy/api/v1/query_range";

fn prometheus() -> PrometheusTarget {
    PrometheusTarget::parse("monitoring/prometheus-operated:9090").expect("a Service")
}

fn claim(name: &str) -> ObjectKey {
    let kind = Kind::Resource(ResourceId::of("", "persistentvolumeclaims"));
    ObjectKey::namespaced(kind, "shop", name)
}

/// The curve of `gauge` for `name`: `values`, one an hour, the last one now.
fn series(name: &str, gauge: &str, values: &[u64]) -> Value {
    labelled(
        json!({"namespace": "shop", "persistentvolumeclaim": name}),
        gauge,
        values,
    )
}

fn labelled(mut metric: Value, gauge: &str, values: &[u64]) -> Value {
    metric["__name__"] = json!(format!("{PREFIX}{gauge}"));
    let first = END - (values.len() as i64 - 1) * HOUR;
    let values: Vec<(i64, String)> = values
        .iter()
        .enumerate()
        .map(|(hour, value)| (first + hour as i64 * HOUR, value.to_string()))
        .collect();
    json!({"metric": metric, "values": values})
}

fn answer(series: &[Value]) -> FakeResponse {
    let body = json!({"status": "success", "data": {"resultType": "matrix", "result": series}});
    FakeResponse::json(200, &body.to_string())
}

async fn ask(
    response: FakeResponse,
    namespaces: &[&str],
) -> (FakeApiServer, Result<Volumes, Unreadable>) {
    let server = FakeApiServer::new();
    server.always(RouteMatch::get(PATH), response);
    let namespaces: Vec<String> = namespaces.iter().map(ToString::to_string).collect();
    let read = read_volumes(&server, &prometheus(), &namespaces, NOW).await;
    assert!(
        server.requests().len() <= 1,
        "one request, never a second try"
    );
    (server, read)
}

/// The only volume of `series`.
async fn measured(series: &[Value]) -> Option<MeasuredVolume> {
    let (_, read) = ask(answer(series), &[]).await;
    let mut measured = read.expect("an answer").measured.into_values();
    let volume = measured.next();
    assert_eq!(measured.next(), None);
    volume
}

/// What a claim of `capacity` bytes shows for `volumes`.
fn seen(
    volumes: Volumes,
    name: &str,
    facts: ClaimFacts,
    mounted: Option<&[&str]>,
) -> Option<VolumeUse> {
    let mounted = MountedClaims {
        claims: mounted
            .unwrap_or_default()
            .iter()
            .map(|name| ("shop".to_string(), name.to_string()))
            .collect(),
        // Without a list, the Pods held are those of another namespace.
        namespaces: mounted
            .is_none()
            .then(|| HashSet::from(["bank".to_string()])),
    };
    VolumesSeen {
        volumes: Some(Arc::new(volumes)),
        mounted: Arc::new(mounted),
    }
    .of(&claim(name), facts)
}

fn bound(capacity: u64) -> ClaimFacts {
    ClaimFacts {
        bound: true,
        block: false,
        capacity: Some(capacity),
    }
}

#[tokio::test(start_paused = true)]
async fn one_request_gives_how_full_every_claim_is() {
    // 25 points: from 10 to 16 Gi, 4 left.
    let used: Vec<u64> = (0..25).map(|hour| 10 * GI + hour * GI / 4).collect();
    let (server, read) = ask(
        answer(&[
            series("data-db-0", USED, &used),
            series("data-db-0", FREE, &[4 * GI]),
            series("data-db-0", CAPACITY, &[21 * GI]),
            series("data-db-0", INODES, &[1_000]),
            series(
                "data-db-0",
                INODES_USED,
                &[100, 100, 100, 100, 100, 100, 100],
            ),
        ]),
        &[],
    )
    .await;
    let volumes = read.expect("the volumes");
    assert_eq!(volumes.at, END * 1_000);
    assert!(volumes.covers(&[]) && volumes.covers(&["shop".to_string()]));
    let key = ("shop".to_string(), "data-db-0".to_string());
    let volume = volumes.measured[&key];
    assert_eq!(volume.used, used[24]);
    // What the file system keeps for itself is not counted, as `df` does.
    assert_eq!(volume.size, Some(20 * GI));
    assert_eq!(
        volume.inodes,
        Some(Filled {
            used: 100,
            total: 1_000
        })
    );
    assert_eq!(
        volume.forecast,
        Some(Forecast::In {
            hours: 16,
            limit: VolumeLimit::Bytes,
            since: None,
        })
    );
    let [request] = server.requests().try_into().expect("one request");
    assert_eq!(
        request.query_value("start"),
        Some((END - 24 * HOUR).to_string())
    );
    assert_eq!(request.query_value("end"), Some(END.to_string()));
    assert_eq!(request.query_value("step").as_deref(), Some("3600"));
    assert_eq!(
        request.query_value("query").as_deref(),
        Some(
            "max by (__name__, cluster, namespace, persistentvolumeclaim) \
             ({__name__=~\"kubelet_volume_stats_\
             (used_bytes|available_bytes|capacity_bytes|inodes|inodes_used)\"})"
        )
    );
}

#[tokio::test(start_paused = true)]
async fn the_namespaces_picked_narrow_the_request_and_odd_names_stay_in_it() {
    let query = async |namespaces: &[&str]| {
        let (server, read) = ask(answer(&[]), namespaces).await;
        let volumes = read.expect("an answer");
        assert!(volumes.measured.is_empty());
        let query = server.requests()[0].query_value("query").expect("a query");
        (query, volumes)
    };
    let (one, volumes) = query(&["shop"]).await;
    assert!(one.ends_with(r#", namespace="shop"})"#), "{one}");
    assert!(volumes.covers(&["shop".to_string()]));
    assert!(!volumes.covers(&["bank".to_string()]) && !volumes.covers(&[]));
    let (two, _) = query(&["shop", r#"a.b"} or up{x=""#]).await;
    assert!(
        two.ends_with(r#", namespace=~"shop|a\\.b\"\\} or up\\{x=\""})"#),
        "{two}"
    );
    // Too many to name: all of them.
    let names: Vec<String> = (0..41).map(|number| format!("team-{number}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let (many, volumes) = query(&names).await;
    assert!(!many.contains("namespace="), "{many}");
    assert!(volumes.covers(&[]));

    let used = used_query(r#"sh"op"#, "data\n");
    assert_eq!(
        used,
        r#"max by (cluster) (kubelet_volume_stats_used_bytes{namespace="sh\"op", persistentvolumeclaim="data\n"})"#
    );
}

#[tokio::test(start_paused = true)]
async fn what_the_driver_does_not_give_is_never_an_empty_volume() {
    // A raw block device: only its size.
    let block = [
        series("raw", USED, &[0]),
        series("raw", FREE, &[0]),
        series("raw", CAPACITY, &[10 * GI]),
        series("raw", INODES, &[0]),
        series("raw", INODES_USED, &[0]),
    ];
    assert_eq!(measured(&block).await, None);
    // Just formatted: something is free.
    let new = [series("new", USED, &[0]), series("new", FREE, &[GI])];
    let volume = measured(&new).await.expect("an empty volume");
    assert_eq!((volume.used, volume.size), (0, Some(GI)));
    // What is used and the size, without what is free: it is not full.
    let half = [
        series("half", USED, &[4 * GI]),
        series("half", FREE, &[0]),
        series("half", CAPACITY, &[10 * GI]),
    ];
    let volume = measured(&half).await.expect("a measure");
    assert_eq!(volume.size, Some(10 * GI));
    // Nothing free for its Pods, whatever the file system keeps.
    let full = [
        series("full", USED, &[96 * GI]),
        series("full", FREE, &[0]),
        series("full", CAPACITY, &[100 * GI]),
    ];
    let volume = measured(&full).await.expect("a measure");
    assert_eq!(volume.size, Some(96 * GI));
    let limit = VolumeLimit::Bytes;
    assert_eq!(volume.forecast, Some(Forecast::Full { limit }));
    // EFS has no end.
    let endless = [
        series("efs", USED, &[4 * GI]),
        series("efs", FREE, &[(1 << 63) - 4 * GI]),
        series("efs", CAPACITY, &[1 << 63]),
    ];
    let volume = measured(&endless).await.expect("a measure");
    assert_eq!(
        (volume.used, volume.size, volume.forecast),
        (4 * GI, None, None)
    );
}

#[tokio::test(start_paused = true)]
async fn an_old_number_is_not_the_present() {
    let mut gone = series("gone", USED, &[GI, GI, GI]);
    gone["values"].as_array_mut().expect("the points").pop();
    let free = series("gone", FREE, &[GI]);
    assert_eq!(measured(&[gone, free]).await, None);
}

#[tokio::test(start_paused = true)]
async fn the_inodes_may_be_full_first() {
    let files: Vec<u64> = (0..25).map(|hour| 800 + hour * 5).collect();
    let volume = measured(&[
        series("cache", USED, &[GI; 25]),
        series("cache", FREE, &[9 * GI]),
        series("cache", INODES, &[1_000]),
        series("cache", INODES_USED, &files),
    ])
    .await
    .expect("a measure");
    assert_eq!(
        volume.forecast,
        Some(Forecast::In {
            hours: 16,
            limit: VolumeLimit::Inodes,
            since: None,
        })
    );
}

#[tokio::test(start_paused = true)]
async fn a_volume_given_twice_is_counted_once_and_two_clusters_never() {
    // A server that does not group: the same volume from two Nodes.
    let node = |node: &str, gauge: &str| {
        let labels = json!({"namespace": "shop", "persistentvolumeclaim": "shared", "node": node});
        labelled(labels, gauge, &[GI])
    };
    let twice = [
        node("a", USED),
        node("b", USED),
        node("a", FREE),
        node("b", FREE),
    ];
    let volume = measured(&twice).await.expect("a measure");
    assert_eq!((volume.used, volume.size), (GI, Some(2 * GI)));

    let of = |cluster: &str| {
        let labels = json!({
            "cluster": cluster, "namespace": "shop", "persistentvolumeclaim": "data",
        });
        labelled(labels, USED, &[GI])
    };
    let (_, read) = ask(answer(&[of("east"), of("west")]), &[]).await;
    let refused = read.expect_err("two clusters");
    assert_eq!(refused.code, Code::UsageHistorySeveralClusters);
    let (_, read) = ask(answer(&[of("east"), of("east")]), &[]).await;
    assert!(read.is_ok());
}

#[tokio::test(start_paused = true)]
async fn a_failure_says_why() {
    let error = json!({"status": "error", "errorType": "execution", "error": "too many samples"});
    let vector = json!({"status": "success", "data": {"resultType": "vector", "result": []}});
    for (response, code) in [
        (
            FakeResponse::kube_status(403, "Forbidden", "no"),
            Code::UsageHistoryForbidden,
        ),
        (FakeResponse::json(403, "{}"), Code::UsageHistoryRefused),
        (
            FakeResponse::json(422, &error.to_string()),
            Code::UsageHistoryQueryFailed,
        ),
        (
            FakeResponse::json(200, &vector.to_string()),
            Code::UsageHistoryNotPrometheus,
        ),
        (
            FakeResponse::json(200, "<html>Grafana</html>"),
            Code::UsageHistoryNotPrometheus,
        ),
        (
            FakeResponse::json(200, &" ".repeat(MAX_VOLUMES_BYTES + 1)),
            Code::UsageHistoryTooLarge,
        ),
    ] {
        let (_, read) = ask(response, &["shop"]).await;
        assert_eq!(read.expect_err("a failure").code, code);
    }
}

fn one(name: &str, volume: MeasuredVolume) -> Volumes {
    Volumes {
        at: END * 1_000,
        namespaces: Vec::new(),
        measured: HashMap::from([(("shop".to_string(), name.to_string()), volume)]),
    }
}

fn of_size(size: u64) -> MeasuredVolume {
    MeasuredVolume {
        used: size / 2,
        size: Some(size),
        capacity: size,
        inodes: None,
        forecast: None,
    }
}

#[test]
fn a_claim_on_a_shared_disk_is_told_apart() {
    let shared = |size: u64, asked: u64| {
        let volume = seen(one("data", of_size(size)), "data", bound(asked), None);
        volume
            .and_then(|volume| volume.meter().copied())
            .expect("a measure")
            .shared_disk
    };
    // The disk of the Node, 500 Gi, behind a claim of 10 Gi.
    assert!(shared(500 * GI, 10 * GI));
    // A file system smaller than its claim, and a size rounded up.
    assert!(!shared(98 * GI / 10, 10 * GI));
    assert!(!shared(12 * GI, 10 * GI));
    let unknown = ClaimFacts {
        capacity: None,
        ..bound(0)
    };
    let volume = seen(one("data", of_size(500 * GI)), "data", unknown, None);
    assert!(volume.is_some_and(|volume| volume.meter().is_some_and(|meter| !meter.shared_disk)));
}

#[test]
fn a_claim_without_a_number_says_why() {
    let why = |facts: ClaimFacts, mounted: Option<&[&str]>| match seen(
        one("other", of_size(GI)),
        "data",
        facts,
        mounted,
    ) {
        Some(VolumeUse::Unmeasured { why }) => why,
        other => panic!("{other:?}"),
    };
    let facts = bound(GI);
    let pending = ClaimFacts {
        bound: false,
        ..facts
    };
    let block = ClaimFacts {
        block: true,
        ..facts
    };
    assert_eq!(why(pending, Some(&["data"])), Unmeasured::Unbound);
    assert_eq!(why(block, Some(&["data"])), Unmeasured::Block);
    assert_eq!(why(facts, Some(&["data"])), Unmeasured::Silent);
    assert_eq!(why(facts, Some(&["web"])), Unmeasured::Unmounted);
    assert_eq!(why(facts, None), Unmeasured::Unknown);

    // Nothing is said while nothing is known.
    let nothing = VolumesSeen::default();
    assert_eq!(nothing.of(&claim("data"), facts), None);
    assert_eq!(seen(Volumes::default(), "data", facts, None), None);
    let elsewhere = Volumes {
        namespaces: vec!["bank".to_string()],
        ..one("other", of_size(GI))
    };
    assert_eq!(seen(elsewhere, "data", facts, None), None);
}

/// Only the namespaces picked were asked for: without a number in them, the others may have some.
#[test]
fn a_namespace_without_a_number_says_nothing_of_the_others() {
    let empty = |namespaces: &[&str]| Volumes {
        namespaces: namespaces.iter().map(ToString::to_string).collect(),
        ..Volumes::default()
    };
    let facts = bound(10 * GI);
    let why = Unmeasured::Unmounted;
    assert_eq!(
        seen(empty(&["shop"]), "data", facts, Some(&[])),
        Some(VolumeUse::Unmeasured { why })
    );
    assert_eq!(seen(empty(&[]), "data", facts, Some(&[])), None);
}

#[test]
fn the_facts_of_a_claim_come_from_its_row_or_from_the_object() {
    let object = json!({
        "spec": {"volumeMode": "Block"},
        "status": {"phase": "Bound", "capacity": {"storage": "10Gi"}},
    });
    let facts = ClaimFacts {
        block: true,
        ..bound(10 * GI)
    };
    assert_eq!(ClaimFacts::of_object(&object), facts);
    let pending = json!({"spec": {"volumeMode": "Filesystem"}, "status": {"phase": "Pending"}});
    let facts = ClaimFacts::of_object(&pending);
    assert_eq!(
        (facts.bound, facts.block, facts.capacity),
        (false, false, None)
    );
    // 90 % and more is nearly full.
    assert_eq!(NEARLY_FULL_PERMILLE, 900);
}

/// The volumes nearly full in `series`, with the request that asked for them.
async fn full(series: &[Value]) -> (Vec<FullVolume>, String) {
    let server = FakeApiServer::new();
    server.always(RouteMatch::get(PATH), answer(series));
    let read = read_full_volumes(&server, &prometheus(), NOW).await;
    let [request] = server.requests().try_into().expect("one request");
    // One instant: the present.
    for bound in ["start", "end"] {
        assert_eq!(request.query_value(bound), Some(END.to_string()));
    }
    let query = request.query_value("query").expect("a query");
    (read.expect("an answer"), query)
}

#[tokio::test(start_paused = true)]
async fn the_prometheus_gives_the_volumes_nearly_full_only() {
    let volume = |name: &str, used: u64, free: u64, total: u64| {
        [(USED, used), (FREE, free), (CAPACITY, total)]
            .map(|(gauge, value)| series(name, gauge, &[value]))
    };
    let mut answered = volume("old", 97 * GI, 3 * GI, 100 * GI).to_vec();
    answered.extend(volume("logs", 9 * GI, GI, 10 * GI));
    // Out of files, with room left.
    answered.extend(volume("cache", GI, 9 * GI, 10 * GI));
    answered.push(series("cache", INODES, &[1_000]));
    answered.push(series("cache", INODES_USED, &[991]));
    // Its driver gives no free part: full for the Prometheus, a third full for `df`.
    answered.extend(volume("odd", 3 * GI, 0, 10 * GI));
    let (full, query) = full(&answered).await;
    let told: Vec<(&str, VolumeLimit, u32)> = full
        .iter()
        .map(|volume| {
            let fill = volume.fill;
            (
                volume.claim.name.as_str(),
                fill.limit,
                fill.filled.permille(),
            )
        })
        .collect();
    assert_eq!(
        told,
        [
            ("cache", VolumeLimit::Inodes, 991),
            ("logs", VolumeLimit::Bytes, 900),
            ("old", VolumeLimit::Bytes, 970),
        ]
    );
    assert_eq!(full[0].claim, claim("cache"));
    assert_eq!(
        query,
        "max by (__name__, cluster, namespace, persistentvolumeclaim) \
         ({__name__=~\"kubelet_volume_stats_\
         (used_bytes|available_bytes|capacity_bytes|inodes|inodes_used)\"} \
         and on (namespace, persistentvolumeclaim) \
         (kubelet_volume_stats_used_bytes / \
         (kubelet_volume_stats_used_bytes + kubelet_volume_stats_available_bytes) >= 0.9 \
         or kubelet_volume_stats_inodes_used / kubelet_volume_stats_inodes >= 0.9) \
         and on () (count(count by (cluster) (kubelet_volume_stats_used_bytes)) == 1))"
    );
}
