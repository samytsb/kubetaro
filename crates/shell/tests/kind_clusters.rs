//! The page "All my clusters" on two real clusters: what a reading says of a cluster that is
//! not open, one that stops answering, one whose certificate or login is wrong, and a login
//! command that runs only once it is approved.
//!
//! Opt-in: `KD_IT_KIND=1 KD_IT_TOOLS=clusters` after `tests/kind/it.sh up`, `load`, and
//! `KD_IT_PULL=1 tests/kind/tools.sh clusters` (see `kind_support`).

mod kind_support;

use std::path::{Path, PathBuf};
use std::process::Command as Program;
use std::time::Duration;

use kd_api::clusters::{ClusterGap, ClusterPart, ClusterReading, GapWhy};
use kd_api::connection::ConnectionFailure;
use kd_api::issues::IssueReason;
use kd_api::{Code, Command, Event};
use kd_shell::clusters::{ClusterReadings, ClusterState, ClusterStates, ClusterStep};
use kd_shell::live::LiveConfig;
use kind_support::drive::{LONG, Session, until, wants};
use kind_support::{
    CONTEXT, Fixture, NS_APP, SA_USER, admin_kubeconfig, bytes_under, exec_kubeconfig_with_marker,
    log_dir, plugin_runs, private_file, witnesses_in,
};
use serde_json::{Value, json};

/// The second cluster, and its node.
const SECOND: &str = "kind-kd-it-two";
const SECOND_NODE: &str = "kd-it-two-control-plane";

/// What stands for the token of somebody who left.
const WITNESS: &str = "kd-it-witness-old-token-3b90";

fn second_kubeconfig() -> PathBuf {
    private_file("kd-it-two.kubeconfig")
}

/// The cluster and the user of the only context of `kubeconfig`, with their keys: never shown.
fn entries(kubeconfig: &Path) -> (Value, Value) {
    let output = Program::new("kubectl")
        .arg("--kubeconfig")
        .arg(kubeconfig)
        .args(["config", "view", "--raw", "-o", "json"])
        .output()
        .expect("kubectl runs");
    let config: Value = serde_json::from_slice(&output.stdout).expect("a kubeconfig");
    let server = config["clusters"][0]["cluster"]["server"].as_str();
    assert!(server.is_some_and(|server| server.starts_with("https://127.0.0.1:")));
    (
        config["clusters"][0]["cluster"].clone(),
        config["users"][0]["user"].clone(),
    )
}

/// `kubectl` on the second cluster, with `text` on its stdin.
fn second(args: &[&str], text: &str) {
    use std::io::Write;
    let mut child = Program::new("kubectl")
        .arg("--kubeconfig")
        .arg(second_kubeconfig())
        .args(["--context", SECOND])
        .args(args)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .expect("kubectl starts");
    let mut input = child.stdin.take().expect("its stdin");
    input.write_all(text.as_bytes()).expect("kubectl reads");
    drop(input);
    assert!(child.wait().expect("kubectl ends").success(), "{args:?}");
}

/// The page, over a kubeconfig of these contexts.
struct Page {
    fixture: Fixture,
    config: LiveConfig,
    readings: ClusterReadings,
}

impl Page {
    /// Each context has its name, its cluster, its user and its namespace. The first one is
    /// the open cluster.
    fn of(contexts: &[(&str, Value, Value, &str)]) -> Page {
        let each = |of: fn(&(&str, Value, Value, &str)) -> Value| {
            contexts.iter().map(of).collect::<Vec<Value>>()
        };
        let config = json!({
            "apiVersion": "v1",
            "kind": "Config",
            "current-context": CONTEXT,
            "clusters": each(|(name, cluster, _, _)| json!({"name": name, "cluster": cluster})),
            "users": each(|(name, _, user, _)| json!({"name": name, "user": user})),
            "contexts": each(|(name, _, _, namespace)| json!({
                "name": name,
                "context": {"cluster": name, "user": name, "namespace": namespace},
            })),
        });
        let fixture = Fixture::new();
        let path = fixture.dir.path().join("clusters.kubeconfig");
        std::fs::write(&path, config.to_string()).expect("the kubeconfig");
        Page {
            config: fixture.config(&path),
            readings: ClusterReadings::new(|| {}),
            fixture,
        }
    }

    fn read(&self, contexts: &[&str]) {
        let contexts = contexts.iter().map(|name| name.to_string()).collect();
        self.readings.read(self.config.clone(), contexts);
    }

    /// The states, once nothing is being read.
    fn rest(&self) -> ClusterStates {
        until("every cluster was read", LONG, || {
            let states = self.readings.states();
            let busy = states.values().any(|state| state.step.is_busy());
            (!busy).then_some(states)
        })
    }

    /// The reading of `context`, read again until it is as `wanted`.
    fn until_read(&self, context: &str, wanted: impl Fn(&ClusterReading) -> bool) {
        let mut last = None;
        for _ in 0..30 {
            self.read(&[context]);
            let states = self.rest();
            let reading = reading(&states, context);
            if wanted(reading) {
                return;
            }
            last = Some((reading.clone(), reading.worst.clone(), reading.gaps.clone()));
            std::thread::sleep(Duration::from_secs(3));
        }
        panic!("{context} never was as it should: {last:#?}");
    }

    /// Stops all. Nothing that was read is in the files of the app nor in its logs.
    fn end(self) {
        self.readings.close();
        for (what, bytes) in [
            ("the files of the app", self.fixture.stored_bytes()),
            ("the logs", bytes_under(&[log_dir().to_path_buf()])),
        ] {
            assert_eq!(witnesses_in(&bytes), Vec::<String>::new(), "in {what}");
            let text = String::from_utf8_lossy(&bytes);
            for private in [WITNESS, SECOND] {
                assert!(!text.contains(private), "{private} in {what}");
            }
        }
    }
}

fn state<'a>(states: &'a ClusterStates, context: &str) -> &'a ClusterState {
    let state = states.get(context);
    state.unwrap_or_else(|| panic!("{context} is not on the page"))
}

fn reading<'a>(states: &'a ClusterStates, context: &str) -> &'a ClusterReading {
    let state = state(states, context);
    assert_eq!(state.step, ClusterStep::Rest, "{context}");
    state.reading.as_ref().expect("what was read")
}

fn failure<'a>(states: &'a ClusterStates, context: &str) -> &'a ConnectionFailure {
    match &state(states, context).step {
        ClusterStep::Failed { failure, .. } => failure,
        other => panic!("{context}: {other:?}"),
    }
}

/// The node of the second cluster, frozen until this is dropped.
struct Frozen;

impl Frozen {
    fn docker(action: &str) -> bool {
        let output = Program::new("docker").args([action, SECOND_NODE]).output();
        output.is_ok_and(|output| output.status.success())
    }

    fn start() -> Frozen {
        assert!(Frozen::docker("pause"), "the node is paused");
        Frozen
    }
}

impl Drop for Frozen {
    fn drop(&mut self) {
        Frozen::docker("unpause");
    }
}

#[test]
fn two_clusters_are_read_and_one_of_them_stops() {
    let test = "two_clusters_are_read_and_one_of_them_stops";
    if !wants(test, "clusters") {
        return;
    }
    let (cluster, user) = entries(&admin_kubeconfig());
    let (other_cluster, other_user) = entries(&second_kubeconfig());
    let page = Page::of(&[
        (CONTEXT, cluster, user, "default"),
        (SECOND, other_cluster, other_user, "default"),
    ]);
    assert!(page.readings.states().is_empty(), "nothing before a click");

    // A new cluster has nothing wrong, and all of it is read.
    page.until_read(SECOND, ClusterReading::quiet);
    // An image that does not exist, in the second one only.
    let broken = json!({
        "apiVersion": "apps/v1",
        "kind": "Deployment",
        "metadata": {"name": "broken", "namespace": "default"},
        "spec": {
            "selector": {"matchLabels": {"app": "broken"}},
            "template": {
                "metadata": {"labels": {"app": "broken"}},
                "spec": {"containers": [{"name": "main", "image": "kd-it.invalid/none:1"}]},
            },
        },
    });
    second(&["apply", "-f", "-"], &broken.to_string());
    page.until_read(SECOND, |reading| {
        reading.whole()
            && reading.problems() == 1
            && reading.worst[0].reason == IssueReason::ImagePull
            && reading.worst[0].cause.key.name == "broken"
    });

    // Both at once: each its own problems, its version, its node and its user.
    page.read(&[CONTEXT, SECOND]);
    let states = page.rest();
    let here = reading(&states, CONTEXT).clone();
    let there = reading(&states, SECOND);
    assert_eq!(there.problems(), 1);
    assert!(here.problems() > 1, "the fixtures: {here:?}");
    assert!(
        here.worst
            .iter()
            .all(|issue| issue.cause.key.name != "broken")
    );
    for (context, reading) in [(CONTEXT, &here), (SECOND, there)] {
        let version = reading.version.as_deref().expect("a version");
        assert!(version.starts_with("v1."), "{context}: {version}");
        let user = state(&states, context).user.as_deref();
        assert_eq!(user, Some("kubernetes-admin"), "{context}");
    }
    let nodes = there.nodes.expect("the nodes");
    assert_eq!((nodes.total, nodes.not_ready), (1, 0));

    // A cluster has the same problems on the page and once it is open.
    let mut open = Session::start();
    open.send(Command::SubscribeIssues);
    let pick = |event| match event {
        Event::IssuesUpdated { issues } => Some(issues),
        _ => None,
    };
    let numbers = (here.critical, here.attention);
    let issues = open.answer("the same number of problems", pick, |issues| {
        (issues.counts.critical, issues.counts.needs_attention) == numbers
    });
    for issue in &here.worst {
        assert!(
            issues.open.iter().any(|open| open.id == issue.id),
            "{issue:#?}"
        );
    }
    open.end(&[]);

    // The second one stops answering. Its row says so and keeps what was read before; the
    // first is read all the same.
    let before = there.clone();
    let frozen = Frozen::start();
    page.read(&[SECOND, CONTEXT]);
    let states = page.rest();
    drop(frozen);
    let failed = failure(&states, SECOND);
    assert_eq!(failed.code, Code::WatchUnreachable, "{failed:?}");
    let server = failed.params.get("server").expect("its address");
    assert!(server.starts_with("https://127.0.0.1:"), "{server}");
    assert_eq!(state(&states, SECOND).reading.as_ref(), Some(&before));
    assert!(reading(&states, CONTEXT).at > here.at);
    // It comes back.
    until("the second cluster answers again", LONG, || {
        page.read(&[SECOND]);
        let states = page.rest();
        (state(&states, SECOND).step == ClusterStep::Rest).then_some(())
    });
    page.end();
}

#[test]
fn a_wrong_address_certificate_or_login_says_which() {
    let test = "a_wrong_address_certificate_or_login_says_which";
    if !wants(test, "clusters") {
        return;
    }
    let (cluster, user) = entries(&admin_kubeconfig());
    let (other_cluster, _) = entries(&second_kubeconfig());
    let with = |field: &str, value: &Value| {
        let mut changed = cluster.clone();
        changed[field] = value.clone();
        changed
    };
    let authority = &other_cluster["certificate-authority-data"];
    assert!(authority.is_string());
    let old = json!({"token": WITNESS});
    let page = Page::of(&[
        (CONTEXT, cluster.clone(), user.clone(), "default"),
        // The certificate of the first cluster, signed by an authority that is not the one of
        // the second.
        (
            "wrong-authority",
            with("certificate-authority-data", authority),
            user.clone(),
            "default",
        ),
        ("old-login", cluster.clone(), old, "default"),
        // Nobody listens there.
        (
            "nowhere",
            with("server", &json!("https://127.0.0.1:1")),
            user,
            "default",
        ),
    ]);
    page.read(&["wrong-authority", "old-login", "nowhere", CONTEXT]);
    let states = page.rest();
    for (context, code) in [
        ("wrong-authority", Code::AuthTlsFailed),
        ("old-login", Code::AuthUnauthorized),
        ("nowhere", Code::WatchUnreachable),
    ] {
        let failed = failure(&states, context);
        assert_eq!(failed.code, code, "{context}: {failed:?}");
        assert_eq!(state(&states, context).reading, None, "{context}");
    }
    // None of them stops the one that works.
    assert!(!reading(&states, CONTEXT).blank);
    page.end();
}

#[test]
fn a_login_command_runs_only_once_it_is_approved() {
    let test = "a_login_command_runs_only_once_it_is_approved";
    if !wants(test, "clusters") {
        return;
    }
    let folder = tempfile::tempdir().expect("a folder");
    let marker = folder.path().join("ran");
    let login = exec_kubeconfig_with_marker(folder.path(), &marker);
    let (cluster, user) = entries(&admin_kubeconfig());
    let (login_cluster, login_user) = entries(&login);
    let page = Page::of(&[
        (CONTEXT, cluster, user, "default"),
        ("reader", login_cluster, login_user, NS_APP),
    ]);
    let asked = || {
        until("the approval", LONG, || {
            match &page.readings.states().get("reader")?.step {
                ClusterStep::Approval(request) => Some(request.clone()),
                _ => None,
            }
        })
    };

    // The question holds nobody else.
    page.read(&["reader", CONTEXT]);
    let request = asked();
    assert_eq!(request.context, "reader");
    assert!(request.program.ends_with("tests/kind/exec-plugin.sh"));
    until("the other cluster", LONG, || {
        page.readings.states()[CONTEXT]
            .reading
            .is_some()
            .then_some(())
    });
    assert_eq!(plugin_runs(&marker), 0, "it ran before the approval");
    // Not the one that was shown.
    page.readings.approve("0".repeat(64));
    // Skipped: it is not read, and it never ran.
    page.readings.skip("reader".to_string());
    let states = page.rest();
    assert_eq!(state(&states, "reader"), &ClusterState::default());
    assert_eq!(plugin_runs(&marker), 0, "it ran without an approval");

    page.read(&["reader"]);
    page.readings.approve(asked().fingerprint);
    let states = page.rest();
    assert_eq!(plugin_runs(&marker), 1);
    // This account may list the Pods and the ExternalSecrets of its namespace, nothing else:
    // each part says what it lacks, and no number is given for the Nodes.
    let read = reading(&states, "reader");
    assert_eq!(state(&states, "reader").user.as_deref(), Some(SA_USER));
    assert!(!read.blank && !read.quiet());
    assert_eq!(read.nodes, None);
    let gap = |part: ClusterPart| {
        let mut gaps = read.gaps.iter();
        gaps.find(|gap| gap.part == part).cloned()
    };
    let refused = |part, within: &[&str]| {
        Some(ClusterGap {
            part,
            why: GapWhy::Forbidden,
            within: within.iter().map(|name| name.to_string()).collect(),
        })
    };
    assert_eq!(gap(ClusterPart::Nodes), refused(ClusterPart::Nodes, &[]));
    assert_eq!(
        gap(ClusterPart::Pods),
        refused(ClusterPart::Pods, &[NS_APP])
    );
    assert!(read.problems() > 0, "the Pods of its namespace that fail");

    // Approved once, for the next times too.
    page.read(&["reader"]);
    let states = page.rest();
    assert!(!reading(&states, "reader").blank);
    assert_eq!(plugin_runs(&marker), 2);
    page.end();
}
