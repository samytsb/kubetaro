//! The page that compares two sides over in-process fake clusters: nothing before it opens, two
//! namespaces of the open cluster over the session, and another cluster over a connection of its
//! own. That one is asked first, never runs a plugin that was not approved, and is closed before
//! the page is told so.

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use kd_api::compare::{CompareReport, CompareRequest, ComparedPlace, OtherCluster, Side};
use kd_api::connection::{ConnectionCommand, ConnectionState};
use kd_api::{Code, Command, Event};
use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use kd_core::live::{ApiRequest, ApiResponse, ApiTransport, BoxFuture, TransportError};
use serde_json::{Value, json};

use super::protected_tests::{CONTEXT, next_matching, send};
use super::tests::{
    Fixture, STEP, approve_plugin, dataset_pods, plugin_credential, pods_cluster, wait_live,
};
use super::{Backend, start};
use crate::live::LiveHost;

/// The context of the other cluster: its user is the exec plugin of the fixture.
const OTHER: &str = "kind-s1";

/// The open cluster and the other one, told apart by the token of the request.
struct Two {
    open: FakeApiServer,
    other: FakeApiServer,
}

impl ApiTransport for Two {
    fn send(&self, request: ApiRequest) -> BoxFuture<'_, Result<ApiResponse, TransportError>> {
        let token = request.headers().get(http::header::AUTHORIZATION);
        if token.is_some_and(|token| token == "Bearer kd-witness-static-token") {
            self.open.send(request)
        } else {
            self.other.send(request)
        }
    }
}

/// Adds the namespace `name`, with one Deployment of `image`.
fn namespace(server: &FakeApiServer, name: &str, image: &str) {
    let core = format!("/api/v1/namespaces/{name}");
    let ok = |path: &str, body: Value| {
        let answer = FakeResponse::json(200, &body.to_string());
        server.always(RouteMatch::get(path), answer);
    };
    ok(&core, json!({"metadata": {"name": name}}));
    let api = json!({"metadata": {"name": "api"}, "spec": {"template": {"spec": {
        "containers": [{"name": "api", "image": image}]}}}});
    let list = |items: Value| json!({"kind": "List", "metadata": {}, "items": items});
    ok(
        &format!("/apis/apps/v1/namespaces/{name}/deployments"),
        list(json!([api])),
    );
    for path in [
        format!("/apis/apps/v1/namespaces/{name}/statefulsets"),
        format!("/apis/apps/v1/namespaces/{name}/daemonsets"),
        format!("/apis/batch/v1/namespaces/{name}/cronjobs"),
        format!("/apis/networking.k8s.io/v1/namespaces/{name}/ingresses"),
        format!("/apis/autoscaling/v2/namespaces/{name}/horizontalpodautoscalers"),
        format!("{core}/services"),
        format!("{core}/configmaps"),
    ] {
        ok(&path, list(json!([])));
    }
    let secrets = format!("{core}/secrets");
    let table = json!({"kind": "Table", "metadata": {}, "rows": [],
                       "columnDefinitions": [{"name": "Name"}, {"name": "Type"}]});
    server.always(
        RouteMatch::get(&secrets).query("includeObject", "None"),
        FakeResponse::json(200, &table.to_string()),
    );
    ok(
        &secrets,
        json!({"kind": "PartialObjectMetadataList", "metadata": {}, "items": []}),
    );
}

/// The two clusters, the page not open yet.
struct Clusters {
    fixture: Fixture,
    host: LiveHost,
    backend: Arc<Two>,
}

impl Clusters {
    /// The plugin of the other cluster runs `plugin`, after it left a mark.
    fn new(plugin: &str) -> Self {
        Clusters::on(CONTEXT, plugin)
    }

    /// The same with `context` open. When it is [`OTHER`], its plugin is approved: each run of
    /// it is one more line of the mark.
    fn on(context: &str, plugin: &str) -> Self {
        let fixture = Fixture::new();
        let mark = fixture.root().join("ran");
        fixture.set_plugin(&format!("echo ran >> '{}'\n{plugin}", mark.display()));
        let open = pods_cluster("jane", &dataset_pods(1));
        namespace(&open, "shop", "shop/api:1.8.2");
        namespace(&open, "shop-staging", "shop/api:1.9.0");
        let other = pods_cluster("ops", &[]);
        namespace(&other, "shop", "shop/api:2.0.0");
        let backend = Arc::new(Two { open, other });
        let transport = Arc::clone(&backend) as Arc<dyn ApiTransport>;
        let mut config = fixture.config(Some(context));
        // Each reading of the Overview holds the way for its time: `holders` would count it.
        config.tuning.overview_probe_every = None;
        let host = start(config, None, Backend::InProcess(transport)).expect("live host starts");
        if context == OTHER {
            approve_plugin(&host);
        }
        wait_live(&host, |status| status.connection.identity.is_confirmed());
        Clusters {
            fixture,
            host,
            backend,
        }
    }

    fn ask(&self, context: Option<&str>, namespace: &str) {
        self.send(CompareRequest::Ask {
            left: "shop".to_string(),
            right: ComparedPlace {
                context: context.map(str::to_string),
                namespace: namespace.to_string(),
            },
        });
    }

    fn send(&self, request: CompareRequest) {
        send(&self.host, Command::Compare { request });
    }

    fn read(&self) {
        self.send(CompareRequest::Read {
            namespace: "shop".to_string(),
        });
    }

    /// The next report for which `wanted` holds.
    fn told(&self, wanted: impl Fn(&CompareReport) -> bool) -> CompareReport {
        let event = next_matching(
            &self.host,
            &mut Vec::new(),
            |event| matches!(event, Event::CompareUpdated { report } if wanted(report)),
        );
        match event {
            Event::CompareUpdated { report } => *report,
            other => panic!("{other:?}"),
        }
    }

    /// The fingerprint of the plugin the page asks to approve.
    fn approval(&self) -> String {
        let report = self.told(|own| matches!(own.other, Some(OtherCluster::Approval(_))));
        match report.other {
            Some(OtherCluster::Approval(request)) => {
                assert_eq!(request.context, OTHER);
                assert_eq!(request.plugin, "kd-fake-plugin");
                assert!(request.program.ends_with("bin/kd-fake-plugin"));
                request.fingerprint
            }
            other => panic!("{other:?}"),
        }
    }

    /// How many times the plugin ran.
    fn runs(&self) -> usize {
        let ran = std::fs::read_to_string(self.fixture.root().join("ran"));
        ran.map_or(0, |text| text.lines().count())
    }

    /// How many times a login that waits said so.
    fn waits(&self) -> usize {
        let waits = std::fs::read_to_string(self.fixture.root().join("waits"));
        waits.map_or(0, |text| text.lines().count())
    }

    /// Waits until that login is over: it says nothing any more.
    fn login_ends(&self) {
        let deadline = Instant::now() + STEP;
        let mut waits = 0;
        while waits != self.waits() {
            assert!(Instant::now() < deadline, "the login still waits");
            waits = self.waits();
            std::thread::sleep(std::time::Duration::from_millis(600));
        }
    }

    /// Who holds the way to the clusters. A connection is one more.
    fn holders(&self) -> usize {
        Arc::strong_count(&self.backend)
    }

    /// The same once the open cluster is quiet: each request of its start holds the way too.
    fn at_rest(&self) -> usize {
        let deadline = Instant::now() + STEP;
        let (mut held, mut looks) = (self.holders(), 0);
        while looks < 15 {
            assert!(Instant::now() < deadline, "never quiet");
            std::thread::sleep(std::time::Duration::from_millis(20));
            let now = self.holders();
            looks = if now == held { looks + 1 } else { 0 };
            held = now;
        }
        held
    }

    /// Waits until the connection to the other cluster is gone.
    fn closes(&self, before: usize) {
        let deadline = Instant::now() + STEP;
        while self.holders() != before {
            let held = self.holders();
            assert!(
                Instant::now() < deadline,
                "{held} held, and {before} before"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    /// Gets new credentials for the open cluster, and waits until its connection is `wanted`.
    fn renew(&self, wanted: impl Fn(&ConnectionState) -> bool) {
        let runs = self.runs();
        self.host
            .answer(ConnectionCommand::Retry)
            .expect("answer sent");
        let done = self.host.wait_for(STEP, |status| {
            self.runs() > runs && wanted(&status.connection.state)
        });
        assert!(done, "{:?}", self.host.connection());
    }

    /// The session of the open cluster was not touched.
    fn still_open(&self) {
        let connection = self.host.connection();
        assert_eq!(connection.state, ConnectionState::Connected);
        assert_eq!(connection.approval, None);
    }
}

fn is_closed(report: &CompareReport) -> bool {
    report.other == Some(OtherCluster::Closed)
}

fn is_asked(report: &CompareReport) -> bool {
    report.other == Some(OtherCluster::Ask) && report.access.is_some()
}

/// Every file under `folder`.
fn files(folder: &Path) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    let mut folders = vec![folder.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
            } else {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

fn granted() -> String {
    format!("echo '{}'\n", plugin_credential())
}

#[test]
fn two_namespaces_of_the_open_cluster_need_no_other_connection() {
    let clusters = Clusters::new(&granted());
    let path = "/apis/apps/v1/namespaces/shop/deployments";
    let asked = || clusters.backend.open.requests_to(path).len();
    assert_eq!(asked(), 0, "nothing before the page opens");
    clusters.ask(None, "shop-staging");
    let report = clusters.told(|own| own.answer.is_some() && !own.reading);
    let answer = report.answer.expect("compared");
    assert_eq!(answer.differ_total, 1);
    assert_eq!(answer.differ[0].lines.len(), 1, "the image");
    assert!(answer.gaps.is_empty(), "{:?}", answer.gaps);
    assert_eq!(report.other, None);
    assert_eq!(asked(), 1);
    clusters.send(CompareRequest::Refresh);
    clusters.told(|own| own.answer.is_some() && !own.reading);
    assert_eq!(asked(), 2);
    // A namespace that is not there is said, and nothing is compared.
    clusters.ask(None, "gone");
    let report = clusters.told(|own| own.read_at.is_some());
    assert_eq!((report.absent, report.answer), (vec![Side::Right], None));
    assert!(clusters.backend.other.requests().is_empty());
    assert_eq!(clusters.runs(), 0);
}

#[test]
fn another_cluster_is_read_once_after_the_approval_and_closed() {
    let clusters = Clusters::new(&granted());
    let other = &clusters.backend.other;
    let before = clusters.at_rest();
    let cache = files(&clusters.fixture.root().join("cache"));
    clusters.ask(Some(OTHER), "shop");
    let report = clusters.told(is_asked);
    let access = report.access.expect("looked up");
    assert_eq!(access.server, "https://k8s.test:6443");
    assert_eq!(access.plugin.as_deref(), Some("kd-fake-plugin"));
    assert!(!access.approved);

    clusters.read();
    let fingerprint = clusters.approval();
    // Not the plugin that was shown.
    let wrong = "0".repeat(64);
    clusters.send(CompareRequest::Approve { fingerprint: wrong });
    clusters.ask(Some(OTHER), "shop");
    clusters.told(|own| matches!(own.other, Some(OtherCluster::Approval(_))));
    assert_eq!(clusters.runs(), 0, "a plugin nobody approved never runs");
    assert!(other.requests().is_empty(), "and nothing is contacted");

    clusters.send(CompareRequest::Approve { fingerprint });
    let report = clusters.told(is_closed);
    assert_eq!(clusters.holders(), before, "closed before the page is told");
    let answer = report.answer.expect("compared");
    assert_eq!((answer.differ_total, answer.lone_total), (1, 0));
    assert!(answer.gaps.is_empty(), "{:?}", answer.gaps);
    assert_eq!(clusters.runs(), 1);
    assert!(other.unmatched().is_empty(), "{:?}", other.unmatched());
    for request in other.requests() {
        let review = request.path.ends_with("/selfsubjectreviews");
        assert!(review || request.method == "GET", "{}", request.path);
        assert!(request.query_value("watch").is_none(), "{}", request.path);
    }
    let requests = other.requests().len();
    clusters.still_open();
    let after = files(&clusters.fixture.root().join("cache"));
    assert_eq!(after, cache, "no store and no last context");

    // Asked again: approved for good, and read once more.
    clusters.send(CompareRequest::Refresh);
    clusters.told(|own| own.reading);
    clusters.told(is_closed);
    assert_eq!(clusters.holders(), before);
    assert_eq!(
        clusters.runs(),
        2,
        "each connection gets its own credentials"
    );
    assert_eq!(other.requests().len(), 2 * requests);
}

#[test]
fn a_plugin_that_is_refused_never_runs() {
    let clusters = Clusters::new(&granted());
    let before = clusters.at_rest();
    clusters.ask(Some(OTHER), "shop");
    clusters.told(is_asked);
    clusters.read();
    let fingerprint = clusters.approval();
    clusters.send(CompareRequest::Reject { fingerprint });
    let report = clusters.told(is_asked);
    assert!(!report.reading);
    clusters.closes(before);
    assert_eq!(clusters.runs(), 0);
    assert!(clusters.backend.other.requests().is_empty());
    clusters.still_open();
    // It is not remembered: the next click asks again.
    clusters.read();
    clusters.approval();
}

#[test]
fn a_login_that_waits_can_be_stopped() {
    let clusters = Clusters::new("echo 'open https://sso.test/device' >&2\n/bin/sleep 30\n");
    let before = clusters.at_rest();
    clusters.ask(Some(OTHER), "shop");
    clusters.told(is_asked);
    clusters.read();
    let fingerprint = clusters.approval();
    clusters.send(CompareRequest::Approve { fingerprint });
    // What the plugin says is shown, as for a session.
    clusters.told(|own| match &own.other {
        Some(OtherCluster::Connecting(ConnectionState::Connecting { stderr_tail, .. })) => {
            !stderr_tail.is_empty()
        }
        Some(OtherCluster::Connecting(ConnectionState::Interactive { url, .. })) => url.is_some(),
        _ => false,
    });
    clusters.send(CompareRequest::Stop);
    clusters.told(is_asked);
    clusters.closes(before);
    assert!(clusters.backend.other.requests().is_empty());
    clusters.still_open();
}

/// What the plugin does at its run number `at`; it gives a token at the other ones.
fn at_run(at: usize, does: &str) -> String {
    let count = "n=0; while read -r _; do n=$((n + 1)); done < \"${0%/bin/*}/ran\"\n";
    format!("{count}if [ $n -eq {at} ]; then\n{does}\nfi\n{}", granted())
}

#[test]
fn new_credentials_of_the_open_cluster_leave_the_other_login_alone() {
    // Run 1 opens the cluster, run 2 is the login of the other side, run 3 renews the first.
    let login = "echo 'open https://sso.test/device' >&2\nexec /bin/sleep 120";
    let clusters = Clusters::on(OTHER, &at_run(2, login));
    let before = clusters.at_rest();
    let waits = |own: &CompareReport| {
        matches!(
            &own.other,
            Some(OtherCluster::Connecting(ConnectionState::Connecting { stderr_tail, .. }))
                if !stderr_tail.is_empty()
        ) || matches!(
            &own.other,
            Some(OtherCluster::Connecting(
                ConnectionState::Interactive { .. }
            ))
        )
    };
    clusters.ask(Some(OTHER), "shop");
    clusters.told(is_asked);
    clusters.read();
    clusters.told(waits);
    clusters.renew(|state| *state == ConnectionState::Connected);
    assert_eq!(clusters.runs(), 3);
    // The page asks where it stands: the login still waits.
    clusters.ask(Some(OTHER), "shop");
    let report = clusters.told(|_| true);
    assert!(waits(&report) && report.reading, "{:?}", report.other);
    assert!(clusters.holders() > before);
    // And it can be stopped.
    clusters.send(CompareRequest::Leave);
    clusters.closes(before);
}

#[test]
fn a_click_while_the_open_cluster_is_not_connected_runs_nothing_later() {
    // Run 2 is the renewal that fails.
    let clusters = Clusters::on(OTHER, &at_run(2, "echo 'no token' >&2; exit 1"));
    clusters.ask(Some(OTHER), "shop");
    clusters.told(is_asked);
    clusters.renew(|state| matches!(state, ConnectionState::Failed { .. }));
    clusters.read();
    let report = clusters.told(|own| own.not_connected);
    assert_eq!(report.other, Some(OtherCluster::Ask));
    assert!(!report.reading);
    clusters.renew(|state| *state == ConnectionState::Connected);
    clusters.told(|own| !own.not_connected && own.access.is_some());
    assert_eq!(clusters.runs(), 3, "the open cluster only");
    // Another click reads it.
    clusters.read();
    clusters.told(is_closed);
    assert_eq!(clusters.runs(), 4);
}

#[test]
fn an_open_cluster_that_fails_ends_the_login_of_the_other_one() {
    // Run 1 opens the cluster, run 2 is the login of the other side, run 3 the renewal that
    // fails.
    let login = "echo 'open https://sso.test/device' >&2\n\
                 while :; do echo waits >> \"${0%/bin/*}/waits\"; /bin/sleep 0.1; done\nfi\n\
                 if [ $n -eq 3 ]; then\necho 'no token' >&2; exit 1";
    let clusters = Clusters::on(OTHER, &at_run(2, login));
    let before = clusters.at_rest();
    clusters.ask(Some(OTHER), "shop");
    clusters.told(is_asked);
    clusters.read();
    clusters.told(|own| {
        own.reading
            && matches!(own.other, Some(OtherCluster::Connecting(_)))
            && clusters.waits() > 0
    });
    clusters.renew(|state| matches!(state, ConnectionState::Failed { .. }));
    let report = clusters.told(|own| own.not_connected);
    assert_eq!(report.other, Some(OtherCluster::Ask));
    assert!(!report.reading);
    clusters.login_ends();
    clusters.closes(before);
    assert_eq!(clusters.runs(), 3);
}

#[test]
fn a_login_that_expired_is_said_and_leaves_the_session_alone() {
    let clusters = Clusters::new(
        "echo 'Error when retrieving token from sso: Token has expired and refresh failed' >&2\n\
         exit 1\n",
    );
    let before = clusters.at_rest();
    clusters.ask(Some(OTHER), "shop");
    clusters.told(is_asked);
    clusters.read();
    let fingerprint = clusters.approval();
    clusters.send(CompareRequest::Approve { fingerprint });
    let report = clusters.told(|own| matches!(own.other, Some(OtherCluster::Failed(_))));
    let Some(OtherCluster::Failed(failure)) = report.other else {
        panic!("not failed");
    };
    assert_eq!(failure.code, Code::AuthCredentialsExpired);
    assert!(!failure.stderr_tail.is_empty());
    clusters.closes(before);
    assert_eq!(clusters.runs(), 1, "not tried again by itself");
    clusters.still_open();
}
