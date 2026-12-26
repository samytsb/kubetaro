//! The periodic reading of `metrics.k8s.io` (metrics-server): the CPU and memory that
//! Nodes and Pods use now. Two plain GETs per turn, through the transport and the LIST
//! scheduler of the session, behind every list the app needs more.
//!
//! - Nothing is asked before discovery answered ([`MetricsServed`]).
//! - A cluster that does not serve the API, at the connection or since, is looked at again
//!   every [`NOT_SERVED_TURNS`] turns, with one light request ([`answers`]) until it does:
//!   metrics-server may be installed, or start again, while the app is open. Discovery leaves
//!   out an API whose server is down, so it cannot tell the two apart.
//! - A turn comes every 30 s ([`UsagePacing`]), every minute above [`MANY_PODS`] Pods:
//!   metrics-server itself measures every 15 s to 60 s.
//! - When the Pods of the whole cluster are refused (403), they are read namespace by
//!   namespace, for the namespaces the app watches; the turns then come further apart, so
//!   that there are never more than about twelve requests a minute. The whole cluster is
//!   asked again after [`REFUSED_TURNS`] turns.
//! - A server that pushes back (429, 5xx, no answer) is left alone longer and longer, as
//!   by the readings of the Overview ([`crate::overview::probe`]).

use std::sync::Arc;
use std::time::Duration;

use http::{HeaderValue, header};
use kd_api::usage::Amount;
use kd_api::{Code, UnixMillis};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use tokio::sync::watch;

use crate::discovery::DiscoveredResource;
use crate::live::{ApiRequest, ApiTransport};
use crate::model::quantity::{cpu_milli, memory_mib};
use crate::model::wire::null_as_default;
use crate::overview::probe::{Failure, ProbeBackoff, Pushback, exchange, now_millis};
use crate::watch::ListScheduler;

/// The API group and its version.
const GROUP: &str = "metrics.k8s.io";
const VERSION: &str = "v1beta1";

/// Above this many Pods the turns come half as often.
pub const MANY_PODS: usize = 1_000;

/// Turns a refused read waits before it is asked again.
const REFUSED_TURNS: u32 = 10;

/// Turns between two looks at a cluster that does not serve the API.
const NOT_SERVED_TURNS: u32 = 10;

/// Namespaces read one by one in the time of one ordinary turn.
const NAMESPACES_PER_TURN: u32 = 5;

/// Whether the cluster serves the usage, as discovery says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MetricsServed {
    /// Discovery did not answer yet.
    #[default]
    Unknown,
    /// It lists the API.
    Yes,
    /// It does not.
    No,
    /// Discovery failed: only a request can tell.
    Maybe,
}

impl MetricsServed {
    /// What the resources found by discovery say.
    pub fn from_resources(resources: &[DiscoveredResource]) -> MetricsServed {
        let listed = resources
            .iter()
            .any(|resource| resource.group == GROUP && resource.version == VERSION);
        if listed {
            MetricsServed::Yes
        } else {
            MetricsServed::No
        }
    }
}

/// The time between two readings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsagePacing {
    /// An ordinary turn.
    pub every: Duration,
}

impl Default for UsagePacing {
    fn default() -> Self {
        UsagePacing {
            every: Duration::from_secs(30),
        }
    }
}

/// What one GET, or one per namespace, gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UsageRead<T> {
    /// Read.
    Read(Vec<T>),
    /// The cluster does not serve the API.
    NotServed,
    /// 403.
    Forbidden,
    /// Another failure.
    Failed(Code),
}

/// A Node as metrics-server measured it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeasuredNode {
    /// Its name.
    pub name: String,
    /// What it uses, the system included.
    pub used: Amount,
}

/// A Pod as metrics-server measured it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeasuredPod {
    /// Its namespace.
    pub namespace: String,
    /// Its name.
    pub name: String,
    /// What each container uses.
    pub containers: Vec<(String, Amount)>,
}

impl MeasuredPod {
    /// The sum of its containers.
    pub fn used(&self) -> Amount {
        self.containers
            .iter()
            .fold(Amount::default(), |sum, (_, used)| sum.plus(*used))
    }
}

/// One turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageReading {
    /// When.
    pub at: UnixMillis,
    /// The time until the next turn, as planned.
    pub every: Duration,
    /// The Nodes.
    pub nodes: UsageRead<MeasuredNode>,
    /// The Pods.
    pub pods: UsageRead<MeasuredPod>,
}

/// Reads the usage forever, each turn to `sink`. `served` tells what discovery found,
/// `namespaces` the ones to read when the whole cluster is refused. Stop it by dropping
/// (aborting) the task that runs it.
pub async fn run_usage<F>(
    transport: Arc<dyn ApiTransport>,
    scheduler: Arc<ListScheduler>,
    pacing: UsagePacing,
    mut served: watch::Receiver<MetricsServed>,
    namespaces: watch::Receiver<Vec<String>>,
    mut sink: F,
) where
    F: FnMut(UsageReading) + Send,
{
    let found = match served
        .wait_for(|served| *served != MetricsServed::Unknown)
        .await
    {
        Ok(found) => *found,
        // Nobody will say: the session ended.
        Err(_) => return,
    };
    let away = pacing.every.saturating_mul(NOT_SERVED_TURNS);
    let mut backoff = ProbeBackoff::default();
    let mut nodes = Refusal::default();
    let mut cluster = Refusal::default();
    if found == MetricsServed::No {
        sink(UsageReading {
            at: now_millis(),
            every: away,
            nodes: UsageRead::NotServed,
            pods: UsageRead::NotServed,
        });
        wait_for_api(&*transport, &scheduler, pacing.every, away).await;
    }
    loop {
        let mut pushback = None;
        let node_read = if nodes.rests() {
            UsageRead::Forbidden
        } else {
            let read = read::<WireNode>(&*transport, &scheduler, None, &mut pushback).await;
            nodes.note(&read);
            measured(read, WireNode::measured)
        };
        let mut asked = 1;
        let pod_read = if let (Some(_), UsageRead::Failed(code)) = (&pushback, &node_read) {
            // The server is in trouble: the Pods wait for the next turn, for the same reason.
            UsageRead::Failed(*code)
        } else {
            let whole = if cluster.rests() {
                UsageRead::Forbidden
            } else {
                let read = read::<WirePod>(&*transport, &scheduler, None, &mut pushback).await;
                cluster.note(&read);
                read
            };
            let read = if whole == UsageRead::Forbidden {
                let plan = namespaces.borrow().clone();
                asked = u32::try_from(plan.len()).unwrap_or(u32::MAX).max(1);
                read_namespaces(&*transport, &scheduler, &plan, &mut pushback).await
            } else {
                whole
            };
            measured(read, WirePod::measured)
        };
        let not_served = node_read == UsageRead::NotServed && pod_read == UsageRead::NotServed;
        let gap = if not_served {
            away
        } else {
            gap_after(pacing.every, asked, &pod_read)
        };
        let wait = backoff.wait(pushback, gap, pacing.every);
        sink(UsageReading {
            at: now_millis(),
            every: gap,
            nodes: node_read,
            pods: pod_read,
        });
        if not_served {
            wait_for_api(&*transport, &scheduler, pacing.every, away).await;
        } else {
            tokio::time::sleep(wait).await;
        }
    }
}

/// Returns once the cluster serves the API: one look every `away`, the first one after it, and
/// later when the server pushes back.
async fn wait_for_api(
    transport: &dyn ApiTransport,
    scheduler: &ListScheduler,
    every: Duration,
    away: Duration,
) {
    let mut backoff = ProbeBackoff::default();
    let mut pushback = None;
    loop {
        tokio::time::sleep(backoff.wait(pushback.take(), away, every)).await;
        if answers(transport, scheduler, &mut pushback).await {
            return;
        }
    }
}

/// Whether the API answers, asked for the list of what it serves: a few hundred bytes. A
/// refusal is an answer: the readings say what is refused.
async fn answers(
    transport: &dyn ApiTransport,
    scheduler: &ListScheduler,
    pushback: &mut Option<Pushback>,
) -> bool {
    let Some(request) = get(format!("/apis/{GROUP}/{VERSION}")) else {
        return false;
    };
    match exchange(transport, scheduler, request, false).await {
        Ok(_) | Err(Failure::Forbidden | Failure::TooLarge) => true,
        Err(Failure::Failed(_, back)) => {
            *pushback = back;
            false
        }
    }
}

/// `GET path`, for JSON.
fn get(path: String) -> Option<ApiRequest> {
    let mut request = http::Request::get(path).body(Vec::new()).ok()?;
    request
        .headers_mut()
        .insert(header::ACCEPT, HeaderValue::from_static("application/json"));
    Some(request)
}

/// The time to the next turn: longer with many Pods, or many namespaces read one by one.
fn gap_after(every: Duration, asked: u32, pods: &UsageRead<MeasuredPod>) -> Duration {
    let many = matches!(pods, UsageRead::Read(pods) if pods.len() > MANY_PODS);
    let ordinary = if many { every.saturating_mul(2) } else { every };
    ordinary.max(every.saturating_mul(asked) / NAMESPACES_PER_TURN)
}

/// A read that was refused and rests for some turns.
#[derive(Debug, Default)]
struct Refusal {
    turns: u32,
}

impl Refusal {
    /// Whether this turn does without it.
    fn rests(&mut self) -> bool {
        let rests = self.turns > 0;
        self.turns = self.turns.saturating_sub(1);
        rests
    }

    fn note<T>(&mut self, read: &UsageRead<T>) {
        if matches!(read, UsageRead::Forbidden) {
            self.turns = REFUSED_TURNS;
        }
    }
}

/// Reads the Pods of each namespace of `plan`. One that answers is enough: the others are
/// not readable, and their Pods are then not measured.
async fn read_namespaces(
    transport: &dyn ApiTransport,
    scheduler: &ListScheduler,
    plan: &[String],
    pushback: &mut Option<Pushback>,
) -> UsageRead<WirePod> {
    let mut found: Option<Vec<WirePod>> = None;
    let mut failure = None;
    for namespace in plan {
        match read::<WirePod>(transport, scheduler, Some(namespace), pushback).await {
            UsageRead::Read(pods) => found.get_or_insert_with(Vec::new).extend(pods),
            UsageRead::Forbidden => {}
            other => failure = Some(other),
        }
        if pushback.is_some() {
            break;
        }
    }
    match (found, failure) {
        (Some(found), _) => UsageRead::Read(found),
        (None, Some(failure)) => failure,
        (None, None) => UsageRead::Forbidden,
    }
}

/// One GET of every `T`, or of those of a namespace.
async fn read<T: Wire>(
    transport: &dyn ApiTransport,
    scheduler: &ListScheduler,
    namespace: Option<&str>,
    pushback: &mut Option<Pushback>,
) -> UsageRead<T> {
    let path = match namespace {
        // Checked by the plan: a namespace name needs no escape.
        Some(namespace) => format!(
            "/apis/{GROUP}/{VERSION}/namespaces/{namespace}/{}",
            T::PLURAL
        ),
        None => format!("/apis/{GROUP}/{VERSION}/{}", T::PLURAL),
    };
    let Some(request) = get(path) else {
        return UsageRead::Failed(Code::WatchError);
    };
    let body = match exchange(transport, scheduler, request, false).await {
        Ok(body) => body,
        Err(Failure::Forbidden) => return UsageRead::Forbidden,
        Err(Failure::TooLarge) => return UsageRead::Failed(Code::WatchError),
        Err(Failure::Failed(Code::DetailNotFound, _)) => return UsageRead::NotServed,
        Err(Failure::Failed(code, back)) => {
            *pushback = back;
            return UsageRead::Failed(code);
        }
    };
    match serde_json::from_slice::<WireList<T>>(&body) {
        Ok(list) => UsageRead::Read(list.items.unwrap_or_default()),
        Err(_) => UsageRead::Failed(Code::WatchError),
    }
}

fn measured<T, M>(read: UsageRead<T>, measure: fn(T) -> M) -> UsageRead<M> {
    match read {
        UsageRead::Read(items) => UsageRead::Read(items.into_iter().map(measure).collect()),
        UsageRead::NotServed => UsageRead::NotServed,
        UsageRead::Forbidden => UsageRead::Forbidden,
        UsageRead::Failed(code) => UsageRead::Failed(code),
    }
}

// ------------------------------------------------------------------ wire

/// An item of `metrics.k8s.io`.
trait Wire: DeserializeOwned + PartialEq {
    /// The last part of its path.
    const PLURAL: &'static str;
}

#[derive(Debug, Deserialize)]
struct WireList<T> {
    items: Option<Vec<T>>,
}

#[derive(Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
struct WireMeta {
    name: String,
    namespace: String,
}

#[derive(Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
struct WireAmount {
    cpu: String,
    memory: String,
}

impl WireAmount {
    /// The numbers; a text that is not a quantity counts for nothing.
    fn amount(&self) -> Amount {
        Amount {
            cpu_milli: cpu_milli(&self.cpu).unwrap_or(0),
            memory_mib: memory_mib(&self.memory).unwrap_or(0),
        }
    }
}

#[derive(Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
struct WireNode {
    metadata: WireMeta,
    usage: WireAmount,
}

impl Wire for WireNode {
    const PLURAL: &'static str = "nodes";
}

impl WireNode {
    fn measured(self) -> MeasuredNode {
        MeasuredNode {
            used: self.usage.amount(),
            name: self.metadata.name,
        }
    }
}

#[derive(Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
struct WireContainer {
    name: String,
    usage: WireAmount,
}

#[derive(Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
struct WirePod {
    metadata: WireMeta,
    #[serde(deserialize_with = "null_as_default")]
    containers: Vec<WireContainer>,
}

impl Wire for WirePod {
    const PLURAL: &'static str = "pods";
}

impl WirePod {
    fn measured(self) -> MeasuredPod {
        MeasuredPod {
            namespace: self.metadata.namespace,
            name: self.metadata.name,
            containers: self
                .containers
                .into_iter()
                .map(|container| {
                    let used = container.usage.amount();
                    (container.name, used)
                })
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::fake::{FakeApiServer, FakeResponse, RouteMatch};

    const NODES: &str = "/apis/metrics.k8s.io/v1beta1/nodes";
    const PODS: &str = "/apis/metrics.k8s.io/v1beta1/pods";
    const API: &str = "/apis/metrics.k8s.io/v1beta1";

    fn pods_of(namespace: &str, name: &str) -> String {
        format!(
            r#"{{"kind":"PodMetricsList","items":[{{
                "metadata":{{"name":"{name}","namespace":"{namespace}"}},
                "timestamp":"2026-12-24T10:00:00Z","window":"15s",
                "containers":[
                    {{"name":"app","usage":{{"cpu":"120345678n","memory":"204800Ki"}}}},
                    {{"name":"proxy","usage":{{"cpu":"5m","memory":"16Mi"}}}}]}}]}}"#
        )
    }

    /// Runs the loop until `turns` readings came.
    async fn turns(
        server: &FakeApiServer,
        served: MetricsServed,
        namespaces: &[&str],
        turns: usize,
    ) -> Vec<UsageReading> {
        let (_served, served) = watch::channel(served);
        let (_plan, plan) =
            watch::channel(namespaces.iter().map(|name| (*name).to_string()).collect());
        let (sender, mut readings) = tokio::sync::mpsc::unbounded_channel();
        let task = tokio::spawn(run_usage(
            Arc::new(server.clone()),
            Arc::new(ListScheduler::new(2)),
            UsagePacing {
                every: Duration::from_millis(5),
            },
            served,
            plan,
            move |reading| {
                let _ = sender.send(reading);
            },
        ));
        let mut found = Vec::new();
        while found.len() < turns {
            match readings.recv().await {
                Some(reading) => found.push(reading),
                None => break,
            }
        }
        task.abort();
        found
    }

    #[tokio::test]
    async fn nodes_and_pods_are_read_as_numbers() {
        let server = FakeApiServer::new();
        server.always(
            RouteMatch::get(NODES),
            FakeResponse::json(
                200,
                r#"{"items":[{"metadata":{"name":"node-a"},"usage":{"cpu":"1500m","memory":"3Gi"}}]}"#,
            ),
        );
        server.always(
            RouteMatch::get(PODS),
            FakeResponse::json(200, &pods_of("payments", "api-0")),
        );
        let readings = turns(&server, MetricsServed::Yes, &[], 1).await;
        let amount = |cpu_milli, memory_mib| Amount {
            cpu_milli,
            memory_mib,
        };
        assert_eq!(
            readings[0].nodes,
            UsageRead::Read(vec![MeasuredNode {
                name: "node-a".to_string(),
                used: amount(1_500, 3_072),
            }])
        );
        let UsageRead::Read(pods) = &readings[0].pods else {
            panic!("read: {:?}", readings[0].pods);
        };
        assert_eq!(pods[0].containers[0], ("app".to_string(), amount(121, 200)));
        assert_eq!(pods[0].used(), amount(126, 216));
    }

    #[tokio::test]
    async fn a_server_that_pushes_back_on_the_nodes_is_not_unreachable_for_the_pods() {
        let server = FakeApiServer::new();
        server.always(RouteMatch::get(NODES), FakeResponse::status(429));
        let readings = turns(&server, MetricsServed::Yes, &[], 1).await;
        let throttled = Code::WatchThrottled;
        assert_eq!(readings[0].nodes, UsageRead::Failed(throttled));
        assert_eq!(readings[0].pods, UsageRead::Failed(throttled));
        assert!(server.requests_to(PODS).is_empty(), "left alone");
    }

    /// What the loop says in `time`, on a paused clock, at the pace of the app.
    async fn during(
        server: &FakeApiServer,
        served: MetricsServed,
        time: Duration,
    ) -> Vec<UsageReading> {
        let (_served, served) = watch::channel(served);
        let (_plan, plan) = watch::channel(Vec::new());
        let mut readings = Vec::new();
        let run = run_usage(
            Arc::new(server.clone()),
            Arc::new(ListScheduler::new(2)),
            UsagePacing::default(),
            served,
            plan,
            |reading| readings.push(reading),
        );
        let ended = tokio::time::timeout(time, run).await;
        assert!(ended.is_err(), "the loop never ends");
        readings
    }

    fn serve_numbers(server: &FakeApiServer) {
        server.always(
            RouteMatch::get(NODES),
            FakeResponse::json(200, r#"{"items":[]}"#),
        );
        server.always(
            RouteMatch::get(PODS),
            FakeResponse::json(200, &pods_of("payments", "api-0")),
        );
    }

    fn is_read(reading: &UsageReading) -> bool {
        matches!(&reading.pods, UsageRead::Read(pods) if pods.len() == 1)
    }

    const MINUTE: Duration = Duration::from_secs(60);

    #[tokio::test(start_paused = true)]
    async fn a_cluster_without_the_api_is_looked_at_again_slowly() {
        let server = FakeApiServer::new();
        let readings = during(&server, MetricsServed::No, 31 * MINUTE).await;
        assert_eq!(readings.len(), 1, "said once");
        assert_eq!(readings[0].nodes, UsageRead::NotServed);
        assert_eq!(readings[0].pods, UsageRead::NotServed);
        assert_eq!(server.requests_to(API).len(), 6, "one every five minutes");
        assert_eq!(server.requests().len(), 6, "and nothing else");
    }

    #[tokio::test(start_paused = true)]
    async fn metrics_server_installed_later_is_read() {
        let server = FakeApiServer::new();
        server.on(RouteMatch::get(API), FakeResponse::json(404, "{}"));
        server.always(RouteMatch::get(API), FakeResponse::json(200, "{}"));
        serve_numbers(&server);
        let readings = during(&server, MetricsServed::No, 15 * MINUTE).await;
        assert_eq!(readings[0].pods, UsageRead::NotServed);
        assert!(readings.len() > 5, "{}", readings.len());
        assert!(readings[1..].iter().all(is_read));
        assert_eq!(
            server.requests_to(API).len(),
            2,
            "nobody looks for it once it answers"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn metrics_server_down_at_the_connection_is_read_once_it_answers() {
        let server = FakeApiServer::new();
        for _ in 0..3 {
            server.on(RouteMatch::get(API), FakeResponse::status(503));
        }
        server.always(RouteMatch::get(API), FakeResponse::json(200, "{}"));
        serve_numbers(&server);
        let down = during(&server, MetricsServed::No, 16 * MINUTE).await;
        assert_eq!(down.len(), 1, "still not there");
        assert_eq!(server.requests().len(), 3, "one request each time");

        let server = FakeApiServer::new();
        server.on(RouteMatch::get(API), FakeResponse::status(503));
        server.always(RouteMatch::get(API), FakeResponse::json(200, "{}"));
        serve_numbers(&server);
        let readings = during(&server, MetricsServed::No, 11 * MINUTE).await;
        assert!(readings.len() > 1 && readings[1..].iter().all(is_read));
    }

    #[tokio::test(start_paused = true)]
    async fn metrics_server_that_goes_away_comes_back() {
        let server = FakeApiServer::new();
        for path in [NODES, PODS] {
            server.on(
                RouteMatch::get(path),
                FakeResponse::json(200, &pods_of("payments", "api-0")),
            );
            server.on(RouteMatch::get(path), FakeResponse::json(404, "{}"));
        }
        server.on(RouteMatch::get(API), FakeResponse::json(404, "{}"));
        server.always(RouteMatch::get(API), FakeResponse::json(200, "{}"));
        serve_numbers(&server);
        let readings = during(&server, MetricsServed::Yes, 12 * MINUTE).await;
        assert!(is_read(&readings[0]));
        assert_eq!(readings[1].pods, UsageRead::NotServed);
        assert!(readings.len() > 2 && readings[2..].iter().all(is_read));
        assert_eq!(server.requests_to(API).len(), 2);
    }

    #[tokio::test]
    async fn a_refused_cluster_is_read_by_namespace() {
        let server = FakeApiServer::new();
        server.always(RouteMatch::get(NODES), FakeResponse::json(403, "{}"));
        server.always(RouteMatch::get(PODS), FakeResponse::json(403, "{}"));
        let of =
            |namespace: &str| format!("/apis/metrics.k8s.io/v1beta1/namespaces/{namespace}/pods");
        server.always(
            RouteMatch::get(&of("payments")),
            FakeResponse::json(200, &pods_of("payments", "api-0")),
        );
        server.always(
            RouteMatch::get(&of("billing")),
            FakeResponse::json(403, "{}"),
        );
        let readings = turns(&server, MetricsServed::Maybe, &["payments", "billing"], 3).await;
        for reading in &readings {
            assert_eq!(reading.nodes, UsageRead::Forbidden);
            assert!(
                matches!(&reading.pods, UsageRead::Read(pods) if pods.len() == 1),
                "{:?}",
                reading.pods
            );
        }
        // The refused reads rest: one request each, not one per turn.
        let asked = |path: &str| {
            server
                .requests()
                .iter()
                .filter(|request| request.path == path)
                .count()
        };
        assert_eq!((asked(NODES), asked(PODS)), (1, 1));
    }

    #[test]
    fn turns_come_further_apart_when_there_is_more_to_read() {
        let every = Duration::from_secs(30);
        let pods = |count: usize| {
            UsageRead::Read(vec![
                MeasuredPod {
                    namespace: String::new(),
                    name: String::new(),
                    containers: Vec::new(),
                };
                count
            ])
        };
        assert_eq!(gap_after(every, 1, &pods(1_000)), every);
        assert_eq!(gap_after(every, 1, &pods(1_001)), every * 2);
        assert_eq!(gap_after(every, 5, &pods(3)), every);
        assert_eq!(gap_after(every, 20, &pods(3)), every * 4);
    }
}
