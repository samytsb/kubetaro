//! The changes of the releases on a live host, over an in-process fake cluster and a `helm`
//! that is a script of the test (the real one is never run: the `PATH` of the host is the
//! folder of the test).
//!
//! - An upgrade is simulated, shown, confirmed, checked once more, then run with exactly what
//!   was simulated; the values are in its stdin and nowhere else.
//! - Nothing goes when the release changed meanwhile, is locked, or when the popup is not the
//!   one of the change prepared; one change runs at a time.
//! - A stop is asked and waited for; a host that stops lets `helm` end.
//! - No `helm`, an old one, a chart that needs others: said, and nothing starts.

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use kd_api::codes::param;
use kd_api::helm::release_key;
use kd_api::helm_change::{
    ChangeGoal, ChangeProblem, ChangeStep, ChangeView, ChartSource, HelmProgram, KeptChart,
    OperationState, ReleaseOperation,
};
use kd_api::protected::ProtectedAction;
use kd_api::{Code, Command, Event, EventMessage, Kind, ObjectKey};
use kd_core::decode_meta::METADATA_MEDIA_TYPE;
use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use serde_json::{Value, json};

use super::protected_tests::{
    CAPTURING, CONTEXT, base64, capture_turn, captured_logs, is_protected_answer,
    kubeconfig_with_a_colon, next_matching, send,
};
use super::tests::{
    Fixture, STEP, approve_plugin, dataset_pods, pods_cluster, start_live, wait_live,
};
use crate::live::LiveHost;
use crate::release_changes::ReleaseChanges;

/// Must be on the screen and in the stdin of `helm` only.
const SECRET: &str = "kd-witness-change-value";

const HISTORY: &str = "/api/v1/namespaces/shop/secrets";

/// The script that stands for `helm`: it writes down what it is asked and gets, and answers
/// with the files of its folder.
const HELM: &str = r#"#!/bin/sh
PATH=/usr/bin:/bin
cd "${0%/*}/../helm" || exit 9
echo "$*" >> asked
case "$*" in
  version*) cat version ;;
  "repo update"*) echo updated >> repositories ;;
  "search repo"*) [ -f found ] || { echo 'Error: no repositories configured' >&2; exit 1; }; cat found ;;
  pull*|package*) for arg; do last="$arg"; done; echo chart > "${last#--destination=}/web-4.3.0.tgz" ;;
  *--dry-run=server*)
    cat > simulated.values; ls "$3" > simulated.chart
    [ -f refused ] && { cat refused >&2; exit 1; }
    cat simulated ;;
  upgrade*|rollback*)
    cat > values; echo "$*" > real; . ./change ;;
esac
"#;

struct Cluster {
    host: LiveHost,
    server: FakeApiServer,
    web: ObjectKey,
    seen: Vec<EventMessage>,
    /// Dropped last: the folders of the host.
    fixture: Fixture,
}

/// The metadata of the Secret of one revision of `web`.
fn labels(number: u32, status: &str) -> Value {
    json!({
        "kind": "PartialObjectMetadata",
        "apiVersion": "meta.k8s.io/v1",
        "metadata": {
            "name": format!("sh.helm.release.v1.web.v{number}"),
            "namespace": "shop",
            "uid": format!("uid-{number}"),
            "resourceVersion": number.to_string(),
            "creationTimestamp": "2026-03-01T10:00:00Z",
            "labels": {"owner": "helm", "name": "web", "status": status,
                "version": number.to_string()},
        },
    })
}

fn history(revisions: &[(u32, &str)]) -> FakeResponse {
    let items: Vec<Value> = revisions
        .iter()
        .map(|(number, status)| labels(*number, status))
        .collect();
    let body = json!({
        "kind": "PartialObjectMetadataList",
        "apiVersion": "meta.k8s.io/v1",
        "metadata": {"resourceVersion": "100"},
        "items": items,
    });
    FakeResponse::json(200, &body.to_string()).content_type(METADATA_MEDIA_TYPE)
}

/// The release `web` at `number`, as Helm writes it.
fn release(number: u32, replicas: u32, chart: Value) -> Value {
    json!({
        "name": "web",
        "namespace": "shop",
        "version": number,
        "info": {"status": "deployed"},
        "chart": chart,
        "config": {"replicas": replicas, "password": SECRET},
        "manifest": format!(
            "---\n# Source: web/templates/web.yaml\napiVersion: apps/v1\nkind: Deployment\n\
             metadata:\n  name: web\nspec:\n  replicas: {replicas}\n"
        ),
    })
}

fn chart() -> Value {
    json!({
        "metadata": {"apiVersion": "v2", "name": "web", "version": "4.2.1"},
        "values": {"replicas": 1},
        "templates": [{"name": "templates/web.yaml", "data": base64(b"kind: Deployment")}],
    })
}

fn secret(release: &Value) -> FakeResponse {
    let packed = base64(release.to_string().as_bytes());
    let body = json!({
        "kind": "Secret",
        "apiVersion": "v1",
        "metadata": {
            "name": format!("sh.helm.release.v1.web.v{}", release["version"]),
            "namespace": "shop",
            "resourceVersion": "2",
        },
        "type": "helm.sh/release.v1",
        "data": {"release": base64(packed.as_bytes())},
    });
    FakeResponse::json(200, &body.to_string())
}

impl Cluster {
    /// A cluster with the release `web` at revision 2, made with `chart`; `latest`: what its
    /// history says at the last check. `change`: what `helm` does, a script.
    fn new(chart: Value, latest: &[(u32, &str)], change: &str) -> Cluster {
        Cluster::reading(chart, latest, change, |_| None)
    }

    /// [`Cluster::new`], whose host reads the kubeconfig `file` gives instead of its own.
    fn reading(
        chart: Value,
        latest: &[(u32, &str)],
        change: &str,
        file: impl FnOnce(&Fixture) -> Option<PathBuf>,
    ) -> Cluster {
        let fixture = Fixture::new();
        let room = fixture.root().join("helm");
        std::fs::create_dir_all(&room).expect("a folder");
        let simulated = release(3, 5, chart.clone()).to_string();
        for (name, text) in [
            ("version", "v3.19.2"),
            ("simulated", simulated.as_str()),
            ("change", change),
        ] {
            std::fs::write(room.join(name), text).expect("a file");
        }
        install(&fixture);
        let pods = dataset_pods(1);
        let server = pods_cluster("jane", &pods);
        server.always(RouteMatch::get(HISTORY), history(latest));
        for (number, replicas) in [(1, 9), (2, 3)] {
            server.always(
                RouteMatch::get(&format!("{HISTORY}/sh.helm.release.v1.web.v{number}")),
                secret(&release(number, replicas, chart.clone())),
            );
        }
        let mut config = fixture.config(Some(CONTEXT));
        if let Some(file) = file(&fixture) {
            config.kubeconfig_flags = vec![file];
        }
        let host = start_live(config, &server);
        wait_live(&host, |status| {
            status.object_count(Kind::Pod) == pods.len()
                && status.connection.identity.is_confirmed()
        });
        Cluster {
            host,
            server,
            web: release_key("shop", "web"),
            seen: Vec::new(),
            fixture,
        }
    }

    fn deployed(change: &str) -> Cluster {
        Cluster::new(chart(), &[(1, "superseded"), (2, "deployed")], change)
    }

    fn releases(&self) -> ReleaseChanges {
        self.host.releases()
    }

    fn file(&self, name: &str) -> String {
        std::fs::read_to_string(self.fixture.root().join("helm").join(name)).unwrap_or_default()
    }

    fn write(&self, name: &str, text: &str) {
        std::fs::write(self.fixture.root().join("helm").join(name), text).expect("a file");
    }

    /// The charts kept in the cache now.
    fn charts(&self) -> Vec<PathBuf> {
        std::fs::read_dir(self.fixture.root().join("cache/helm"))
            .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
            .unwrap_or_default()
    }

    /// Waits until nothing is read or simulated any more.
    fn settled(&self) -> ChangeView {
        let releases = self.releases();
        until("the change", || {
            releases.view().is_some_and(|view| !view.works())
        });
        releases.view().expect("a change")
    }

    fn edit(&self) -> ChangeView {
        self.releases().edit(&self.web, 2);
        self.settled()
    }

    /// The editor opened, then its text simulated with the chart of the release.
    fn check(&self) -> ChangeView {
        let view = self.edit();
        assert_eq!(view.step, ChangeStep::Editing { problem: None });
        self.releases().check(values(), ChartSource::Kept);
        self.settled()
    }

    /// Why the change being prepared cannot go on.
    fn problem(&self) -> ChangeProblem {
        match self.settled().step {
            ChangeStep::Editing {
                problem: Some(problem),
            }
            | ChangeStep::Failed(problem) => problem,
            step => panic!("{step:?}"),
        }
    }

    fn upgrade(&self, change: u64) -> ProtectedAction {
        ProtectedAction::UpgradeRelease {
            release: self.web.clone(),
            change,
            revert: false,
        }
    }

    /// Opens the popup of `action`; its number.
    fn ask(&mut self, action: ProtectedAction) -> u64 {
        send(&self.host, Command::RequestProtectedAction { action });
        self.asked()
    }

    fn asked(&mut self) -> u64 {
        match next_matching(&self.host, &mut self.seen, is_protected_answer) {
            Event::ConfirmationRequired { request } => request.request,
            other => panic!("{other:?}"),
        }
    }

    /// Presses the button of the popup `request`.
    fn confirm(&mut self, request: u64) -> Event {
        send(&self.host, Command::ConfirmProtectedAction { request });
        next_matching(&self.host, &mut self.seen, |event| {
            is_protected_answer(event) || matches!(event, Event::ReleaseChanging { .. })
        })
    }

    /// Asks for `action` and confirms it at once.
    fn go(&mut self, action: ProtectedAction) {
        let request = self.ask(action);
        let answer = self.confirm(request);
        assert!(
            matches!(&answer, Event::ReleaseChanging { release } if *release == self.web),
            "{answer:?}"
        );
    }

    fn ended(&self) -> ReleaseOperation {
        let releases = self.releases();
        let web = &self.web;
        until("the end of helm", || {
            releases
                .operation(web)
                .is_some_and(|operation| !operation.runs())
        });
        releases.operation(web).expect("an operation")
    }
}

fn install(fixture: &Fixture) {
    use std::os::unix::fs::PermissionsExt;
    let program = fixture.bin_dir().join("helm");
    std::fs::write(&program, HELM).expect("the script");
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).expect("its rights");
}

fn values() -> String {
    format!("password: {SECRET}\nreplicas: 5\n")
}

/// Waits until `ready` holds.
fn until(what: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + STEP;
    while !ready() {
        assert!(Instant::now() < deadline, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn an_upgrade_is_simulated_confirmed_then_run_with_the_same_values_and_chart() {
    let _turn = capture_turn();
    let logs = captured_logs();
    CAPTURING.store(true, Ordering::SeqCst);
    let mut cluster = Cluster::deployed("ls \"$3\" > chart");
    let releases = cluster.releases();
    assert_eq!(releases.program(), HelmProgram::Unknown);
    releases.look();
    until("helm", || releases.program() == HelmProgram::Found);

    // The editor starts from the values given by the user.
    let view = cluster.edit();
    let base = view.base.clone().expect("a base");
    assert_eq!(
        base.values.expose(),
        format!("password: {SECRET}\nreplicas: 3\n")
    );
    assert_eq!(base.kept, KeptChart::Whole);
    assert_eq!(cluster.file("asked"), "", "helm is not needed to edit");

    // The simulation: nothing changes.
    releases.check(values(), ChartSource::Kept);
    let view = cluster.settled();
    let review = view.review().expect("a review");
    assert_eq!(review.objects.len(), 1);
    assert_eq!(cluster.file("simulated.values"), values());
    assert_eq!(cluster.file("real"), "");
    assert_eq!(cluster.charts().len(), 1);
    let facts = releases.prepared(view.id).expect("facts");
    assert_eq!((facts.from, facts.to, facts.counts.changed), (2, 3, 1));
    assert_eq!(releases.prepared(view.id - 1), None);

    // The popup, its option, then the upgrade.
    let request = cluster.ask(cluster.upgrade(view.id));
    send(
        &cluster.host,
        Command::ChangeProtectedOption { request, on: true },
    );
    let request = cluster.asked();
    assert_eq!(cluster.file("real"), "", "nothing before the button");
    let answer = cluster.confirm(request);
    assert!(
        matches!(answer, Event::ReleaseChanging { .. }),
        "{answer:?}"
    );
    let end = cluster.ended();
    assert_eq!(end.state, OperationState::Done);
    assert_eq!((end.from, end.to, end.goal), (2, 3, ChangeGoal::Upgrade));
    assert_eq!(releases.view(), None, "the editor closed");
    assert_eq!(cluster.file("values"), values());
    assert_eq!(cluster.file("chart"), cluster.file("simulated.chart"));
    let asked = cluster.file("asked");
    let upgrades: Vec<&str> = asked
        .lines()
        .filter(|line| line.starts_with("upgrade"))
        .collect();
    assert_eq!(upgrades.len(), 2, "{asked}");
    assert_eq!(
        upgrades[0].strip_suffix(" --dry-run=server"),
        upgrades[1].strip_suffix(" --atomic"),
        "{asked}"
    );
    until("the chart to go", || cluster.charts().is_empty());
    releases.close(end.id);
    assert_eq!(releases.operation(&cluster.web), None);

    // No value but in the stdin of helm.
    let Cluster {
        host,
        server,
        seen,
        fixture,
        ..
    } = cluster;
    host.shutdown().expect("host stops");
    CAPTURING.store(false, Ordering::SeqCst);
    let logged = logs.lock().map(|buffer| buffer.clone()).unwrap_or_default();
    let logged = String::from_utf8_lossy(&logged);
    for line in ["helm change started", "helm change ended"] {
        // Other tests log too.
        let ours = format!("{line} id={} ", end.id);
        assert_eq!(logged.matches(&ours).count(), 1, "{line}");
    }
    let stored = String::from_utf8_lossy(&fixture.stored_bytes()).into_owned();
    let events: Vec<String> = seen
        .iter()
        .flat_map(|message| {
            [
                format!("{message:?}"),
                serde_json::to_string(message).unwrap_or_default(),
            ]
        })
        .collect();
    for witness in [SECRET.to_string(), base64(SECRET.as_bytes())] {
        for (what, text) in [
            ("the logs", logged.as_ref()),
            ("the folders of the app", &stored),
            ("the arguments", &asked),
            ("a change", &format!("{view:?} {facts:?} {end:?}")),
            ("an event", &events.join("\n")),
        ] {
            assert!(!text.contains(&witness), "a value in {what}");
        }
    }
    assert!(
        server.requests().iter().all(|request| {
            request.method == http::Method::GET || request.path.contains("selfsubject")
        }),
        "the app wrote by itself"
    );
}

/// The page of a release asks for `helm` once, when it opens: opened from the rows that stay
/// on screen while no session runs, it gets its answer with the next session.
#[test]
fn helm_is_looked_for_once_a_session_runs() {
    let fixture = Fixture::new();
    install(&fixture);
    let server = pods_cluster("jane", &[]);
    let host = start_live(fixture.config(None), &server);
    assert!(
        host.wait_for(STEP, |status| status.connection.approval.is_some()),
        "{:?}",
        host.connection()
    );
    let releases = host.releases();
    releases.look();
    approve_plugin(&host);
    until("helm", || releases.program() == HelmProgram::Found);
    host.shutdown().expect("host stops");
}

#[test]
fn a_roll_back_compares_two_revisions_then_runs() {
    let mut cluster = Cluster::deployed("echo 'Error: kd rollback refused' >&2; exit 1");
    let releases = cluster.releases();
    releases.compare(&cluster.web, 2, 1);
    let view = cluster.settled();
    assert_eq!(view.goal, ChangeGoal::Rollback { to: 1 });
    let review = view.review().expect("a review");
    let fields = &review.objects[0].fields;
    assert_eq!(
        (fields[0].before.as_deref(), fields[0].after.as_deref()),
        (Some("3"), Some("9"))
    );
    assert_eq!(cluster.file("asked"), "", "helm is not needed to compare");

    cluster.go(ProtectedAction::RollBackRelease {
        release: cluster.web.clone(),
        change: view.id,
        revision: 1,
    });
    let end = cluster.ended();
    assert!(!end.can_stop());
    let OperationState::Failed {
        problem: ChangeProblem::Said(Some(said)),
        reverted: false,
    } = &end.state
    else {
        panic!("{end:?}");
    };
    assert!(said.expose().contains("kd rollback refused"));
    assert!(cluster.file("real").starts_with("rollback web 1 "));
    assert_eq!(cluster.file("values"), "", "nothing goes by stdin");
}

#[test]
fn nothing_is_sent_when_the_release_changed_or_is_locked() {
    for (latest, expected) in [
        (
            vec![(2, "superseded"), (3, "deployed")],
            ChangeProblem::Changed,
        ),
        (vec![(2, "pending-upgrade")], ChangeProblem::Pending),
        (vec![(2, "uninstalling")], ChangeProblem::Pending),
        (vec![], ChangeProblem::Changed),
    ] {
        let mut cluster = Cluster::new(chart(), &latest, "");
        let view = cluster.check();
        cluster.go(cluster.upgrade(view.id));
        assert_eq!(cluster.problem(), expected);
        assert_eq!(cluster.file("real"), "");
        assert_eq!(cluster.releases().operations(), []);
        // The number of the popup is no longer the one prepared.
        assert_eq!(cluster.releases().prepared(view.id), None);
    }
}

/// Preparing a change reads Secrets, and so does its last check. A refusal gives the whole
/// command that checks the right that lacks.
#[test]
fn a_refused_secret_gives_the_command_that_checks_the_right() {
    let mut cluster = Cluster::deployed("");
    let releases = cluster.releases();
    let refused = |cluster: &Cluster, path: &str| {
        let body = FakeResponse::kube_status(403, "Forbidden", "secrets is forbidden");
        cluster.server.always(RouteMatch::get(path), body);
    };
    let unread = |problem: ChangeProblem| match problem {
        ChangeProblem::Unread { code, params } => (code, params[param::COMMAND].clone()),
        other => panic!("{other:?}"),
    };
    let check = |verb: &str| {
        format!("kubectl auth can-i {verb} secrets --namespace=shop --context={CONTEXT}")
    };

    refused(&cluster, &format!("{HISTORY}/sh.helm.release.v1.web.v1"));
    releases.compare(&cluster.web, 2, 1);
    let to_compare = unread(cluster.problem());
    assert_eq!(to_compare, (Code::RevealForbidden, check("get")));

    let view = cluster.check();
    refused(&cluster, HISTORY);
    cluster.go(cluster.upgrade(view.id));
    assert_eq!(
        unread(cluster.problem()),
        (Code::RbacForbidden, check("list"))
    );
    assert_eq!(cluster.file("real"), "", "nothing was sent");

    refused(&cluster, &format!("{HISTORY}/sh.helm.release.v1.web.v2"));
    cluster.edit();
    assert_eq!(
        unread(cluster.problem()),
        (Code::RevealForbidden, check("get"))
    );
}

#[test]
fn a_popup_of_another_change_is_refused() {
    let mut cluster = Cluster::deployed("");
    let releases = cluster.releases();
    let view = cluster.check();
    let request = cluster.ask(cluster.upgrade(view.id));
    // Back to the editor while the popup is open.
    releases.back();
    assert_eq!(
        cluster.settled().step,
        ChangeStep::Editing { problem: None }
    );
    let answer = cluster.confirm(request);
    assert!(
        matches!(
            &answer,
            Event::ActionUnavailable {
                code: Code::ProtectedRequestStale,
                ..
            }
        ),
        "{answer:?}"
    );
    assert_eq!(cluster.file("real"), "");
    assert_eq!(releases.operations(), []);
}

#[test]
fn an_upgrade_stops_when_it_is_asked_and_runs_alone() {
    let mut cluster = Cluster::deployed(
        "trap 'echo stopped > end; exit 1' TERM; echo > started; \
         while :; do sleep 0.05; done",
    );
    let releases = cluster.releases();
    let view = cluster.check();
    cluster.go(cluster.upgrade(view.id));
    until("helm to start", || !cluster.file("started").is_empty());
    assert_eq!(releases.running().len(), 1);

    // Another change of the same release waits.
    let other = cluster.check();
    let request = cluster.ask(cluster.upgrade(other.id));
    let answer = cluster.confirm(request);
    assert!(
        matches!(answer, Event::ActionUnavailable { .. }),
        "{answer:?}"
    );

    releases.stop(&cluster.web);
    assert_eq!(cluster.ended().state, OperationState::Stopped);
    assert_eq!(cluster.file("end"), "stopped\n");
    assert!(releases.running().is_empty());
}

#[test]
fn helm_ends_by_itself_when_the_host_stops() {
    let mut cluster = Cluster::deployed(
        "echo > started; while [ ! -f leave ]; do sleep 0.02; done; \
         echo 'a word on the way' >&2; echo done > end",
    );
    let view = cluster.check();
    cluster.go(cluster.upgrade(view.id));
    until("helm to start", || !cluster.file("started").is_empty());
    let Cluster { host, fixture, .. } = cluster;
    host.shutdown().expect("host stops");
    let room = fixture.root().join("helm");
    assert!(!room.join("end").exists());
    assert!(crate::release_changes::any_runs());
    std::fs::write(room.join("leave"), "").expect("a file");
    until("the end of helm", || room.join("end").exists());
}

#[test]
fn what_helm_cannot_do_is_said() {
    let cluster = Cluster::deployed("");
    let releases = cluster.releases();
    let check = |source: ChartSource| {
        releases.edit(&cluster.web, 2);
        cluster.settled();
        releases.check(values(), source);
        cluster.settled()
    };

    // Its own words, on the screen only.
    cluster.write(
        "refused",
        "Error: UPGRADE FAILED: kd replicas must be a number\n",
    );
    check(ChartSource::Kept);
    let ChangeProblem::Said(Some(said)) = cluster.problem() else {
        panic!("what helm said");
    };
    assert!(said.expose().contains("kd replicas must be a number"));
    std::fs::remove_file(cluster.fixture.root().join("helm/refused")).expect("removed");
    assert!(
        cluster.charts().is_empty(),
        "the chart went with the refusal"
    );

    // Values that helm would read in part, or an address with a password.
    releases.check(format!("{}---\na: 1\n", values()), ChartSource::Kept);
    assert_eq!(cluster.problem(), ChangeProblem::SecondDocument(3));
    let address = |reference: &str| ChartSource::Address {
        reference: reference.to_string(),
        version: String::new(),
    };
    check(address("https://jane:secret@charts.example.com"));
    assert_eq!(cluster.problem(), ChangeProblem::PasswordInAddress);
    check(address("bitnami"));
    assert_eq!(cluster.problem(), ChangeProblem::BadChart);

    // A chart that comes from elsewhere.
    let from = ChartSource::Repository {
        chart: "bitnami/web".to_string(),
        version: "4.3.0".to_string(),
    };
    assert!(check(from).review().is_some());
    let folder = cluster.fixture.root().join("mychart");
    std::fs::create_dir_all(&folder).expect("a folder");
    assert!(check(ChartSource::Local(folder)).review().is_some());
    let asked = cluster.file("asked");
    assert!(
        asked.contains("pull bitnami/web --version=4.3.0 --destination="),
        "{asked}"
    );
    assert!(asked.contains("/mychart --destination="), "{asked}");

    // Too old to simulate an upgrade, then gone.
    cluster.write("version", "v3.12.3");
    releases.look();
    check(ChartSource::Kept);
    assert_eq!(
        cluster.problem(),
        ChangeProblem::OldHelm("3.12".to_string())
    );
    std::fs::remove_file(cluster.fixture.bin_dir().join("helm")).expect("removed");
    releases.look();
    until("no helm", || releases.program() == HelmProgram::Missing);
    check(ChartSource::Kept);
    assert_eq!(cluster.problem(), ChangeProblem::NoHelm);
    assert_eq!(cluster.file("real"), "");
}

/// No `KUBECONFIG` can hold a path with a `:`: `helm` would read the default file, and could
/// change another cluster. It is there all the same, so it is not said to be missing.
#[test]
fn a_kubeconfig_path_that_no_list_can_hold_starts_no_helm() {
    let latest = [(1, "superseded"), (2, "deployed")];
    let cluster = Cluster::reading(chart(), &latest, "", |fixture| {
        Some(kubeconfig_with_a_colon(fixture))
    });
    let releases = cluster.releases();
    releases.look();
    until("helm", || releases.program() == HelmProgram::Found);
    cluster.edit();
    releases.check(values(), ChartSource::Kept);
    assert_eq!(
        cluster.problem(),
        ChangeProblem::Unread {
            code: Code::ExecInvalidArgument,
            params: kd_api::Params::new(),
        }
    );
    assert_eq!(cluster.file("asked"), "", "helm never ran");
}

#[test]
fn a_chart_that_needs_others_comes_from_elsewhere() {
    let mut depends = chart();
    depends["metadata"]["dependencies"] = json!([{"name": "redis", "version": "19.0.0"}]);
    let cluster = Cluster::new(depends, &[(2, "deployed")], "");
    let view = cluster.edit();
    let names = vec!["redis".to_string()];
    assert_eq!(
        view.base.expect("a base").kept,
        KeptChart::Depends(names.clone())
    );
    cluster.releases().check(values(), ChartSource::Kept);
    assert_eq!(cluster.problem(), ChangeProblem::Incomplete(names));
}

#[test]
fn the_versions_of_the_chart_come_from_the_repositories_of_helm() {
    let cluster = Cluster::deployed("");
    let releases = cluster.releases();
    let read = |update: bool| {
        releases.read_versions(update);
        until("the versions", || !releases.versions().reads);
        releases.versions()
    };
    cluster.edit();
    // No repository at all is not a failure.
    let none = read(false);
    assert_eq!(
        (none.found.map(|found| found.len()), none.problem),
        (Some(0), None)
    );
    let found = json!([
        {"name": "bitnami/web", "version": "4.3.0", "app_version": "1.1"},
        {"name": "bitnami/web-tools", "version": "9.0.0", "app_version": "9"},
    ]);
    cluster.write("found", &found.to_string());
    assert_eq!(read(false).found.expect("versions").len(), 1);
    assert_eq!(
        cluster.file("repositories"),
        "",
        "no network without a click"
    );
    read(true);
    assert_eq!(cluster.file("repositories"), "updated\n");
    // They go with the editor.
    releases.forget();
    assert_eq!(releases.versions().found, None);
}
