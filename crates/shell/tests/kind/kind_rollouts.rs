//! The Rollouts of a real Argo Rollouts: a canary by weights without a traffic router (its
//! pauses, each order of the app, the refusals, a version that changes while the popup is
//! open), analyses that fail, pass and do not decide, a blue-green, and a Rollout whose Pods
//! come from a Deployment.
//!
//! The orders are the only thing of these pages that changes a cluster: each one is looked at
//! in the cluster, with `kubectl`.
//!
//! Opt-in: `KD_IT_KIND=1 KD_IT_TOOLS=argo-rollouts` after `tests/kind/it.sh up` and
//! `KD_IT_PULL=1 tests/kind/tools.sh argo-rollouts` (see `kind_support`).

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use crate::kind_support;
use crate::kind_support::drive::{
    LONG, Session, apply, assert_applied, code_of, field, kubectl_with, namespace, object,
    resource, until, wants,
};
use crate::kind_support::kubectl;
use kd_api::argo_rollout::{
    Plan, ROLLOUTS, RolloutDepth, RolloutFacts, RolloutOrder, RolloutPhase, RolloutRuns,
    RolloutRunsState, RunMoment, RunPhase, StepChange, VersionRole, Why,
};
use kd_api::{Code, Command, ConfirmationRequest, Event, ObjectKey, ProtectedAction, ResourceId};
use serde_json::{Value, json};

const GROUP: &str = "argoproj.io";

/// The columns the app adds to the list.
const PHASE: &str = "Phase";
const STEP: &str = "Step";
const WEIGHT: &str = "Weight (%)";

/// Pods that never stop by themselves, and say their version.
fn template(version: &str) -> Value {
    json!({
        "metadata": {"labels": {"app": "api"}},
        "spec": {
            "terminationGracePeriodSeconds": 0,
            "containers": [{
                "name": "main",
                "image": "__IMAGE__",
                "command": ["sleep", "86400"],
                "env": [{"name": "VERSION", "value": version}],
            }],
        },
    })
}

/// The Rollout `api` of a namespace.
struct Rollout {
    key: ObjectKey,
}

impl Rollout {
    /// Creates it with its first version, `one`.
    fn create(ns: &str, replicas: u32, strategy: &Value) -> Self {
        Self::of(
            ns,
            json!({
                "replicas": replicas,
                "strategy": strategy,
                "selector": {"matchLabels": {"app": "api"}},
                "template": template("one"),
            }),
        )
    }

    fn of(ns: &str, spec: Value) -> Self {
        let rollout = json!({
            "apiVersion": "argoproj.io/v1alpha1",
            "kind": "Rollout",
            "metadata": {"name": "api", "namespace": ns},
            "spec": spec,
        });
        apply(&rollout.to_string());
        Self {
            key: object(GROUP, ROLLOUTS, ns, "api"),
        }
    }

    fn ns(&self) -> &str {
        self.key.namespace.as_deref().expect("a namespace")
    }

    /// Changes its spec as its owner would.
    fn change(&self, spec: &Value) {
        change(self.ns(), "rollouts.argoproj.io/api", spec);
    }

    /// One field of it, as the cluster holds it now.
    fn says(&self, path: &str) -> String {
        field(self.ns(), "rollouts.argoproj.io/api", path)
    }

    /// Waits until the cluster runs this many Pods of each version, and no other.
    fn wait_pods(&self, wanted: &[(&str, usize)]) {
        let wanted: BTreeMap<String, usize> = wanted
            .iter()
            .map(|(version, count)| ((*version).to_string(), *count))
            .collect();
        until(&format!("the Pods {wanted:?}"), LONG, || {
            let mut found = BTreeMap::new();
            for line in kubectl(&[
                "-n",
                self.ns(),
                "get",
                "pods",
                "-l",
                "app=api",
                "-o",
                "jsonpath={range .items[*]}{.spec.containers[0].env[0].value}{\"\\n\"}{end}",
            ])
            .lines()
            {
                *found.entry(line.to_string()).or_insert(0) += 1;
            }
            (found == wanted).then_some(())
        });
    }

    /// The names of its Pods.
    fn pods(&self) -> BTreeSet<String> {
        let args = [
            "-n",
            self.ns(),
            "get",
            "pods",
            "-l",
            "app=api",
            "-o",
            "name",
        ];
        kubectl(&args).lines().map(str::to_string).collect()
    }

    /// Where the app says it stands, once `wanted`.
    fn depth(
        &self,
        session: &mut Session,
        what: &str,
        wanted: impl Fn(&RolloutDepth) -> bool,
    ) -> RolloutDepth {
        session.detail(&self.key, what, |view| {
            let depth = resource(view)?.rollout.as_deref()?;
            wanted(depth).then(|| depth.clone())
        })
    }

    /// Waits until the app says it waits for `why`, with the weight it asks for in place.
    fn waits(&self, session: &mut Session, why: &Why) -> RolloutDepth {
        self.depth(session, &format!("{why:?}"), |depth| {
            depth.why.as_ref() == Some(why) && depth.actual == depth.wanted
        })
    }

    fn action(&self, order: RolloutOrder) -> ProtectedAction {
        ProtectedAction::OrderRollout {
            object: self.key.clone(),
            order,
        }
    }

    /// The popup of `order`, once it read the Rollout, and what it says.
    fn popup(
        &self,
        session: &mut Session,
        order: RolloutOrder,
    ) -> (ConfirmationRequest, RolloutFacts) {
        let request = session.popup(self.action(order), |request| {
            let facts = request.write.as_ref();
            facts.is_some_and(|facts| facts.rollout.is_some())
        });
        let facts = request
            .write
            .as_ref()
            .and_then(|facts| facts.rollout.clone());
        (request, *facts.expect("what it does"))
    }

    /// Gives `order`; what its popup said.
    fn order(&self, session: &mut Session, order: RolloutOrder) -> RolloutFacts {
        let (request, facts) = self.popup(session, order);
        assert_applied(&session.press(request.request));
        facts
    }

    fn assert_refused(&self, session: &mut Session, order: RolloutOrder, code: Code) {
        assert_eq!(session.refused(self.action(order)), code, "{order:?}");
    }

    /// What the app read of its versions and its analyses, once `wanted`.
    fn runs(
        &self,
        session: &mut Session,
        what: &str,
        wanted: impl Fn(&RolloutRuns) -> bool,
    ) -> RolloutRuns {
        until(what, LONG, || {
            session.send(Command::CloseDetail);
            session.send(Command::OpenDetail {
                key: self.key.clone(),
            });
            let read = session.next("the analyses", LONG, |event| {
                matches!(event, Event::RolloutRunsUpdated { update }
                    if update.key == self.key && update.state != RolloutRunsState::Reading)
            });
            let Event::RolloutRunsUpdated { update } = read else {
                unreachable!("matched above");
            };
            let RolloutRunsState::Read { runs } = update.state else {
                unreachable!("matched above");
            };
            assert_eq!(runs.refused, None);
            wanted(&runs).then_some(*runs)
        })
    }
}

/// Changes the spec of an object, with a merge.
fn change(ns: &str, object: &str, spec: &Value) {
    let patch = json!({"spec": spec})
        .to_string()
        .replace("__IMAGE__", &kind_support::drive::image());
    let args = [
        "-n",
        ns,
        "patch",
        object,
        "--type=merge",
        "--patch-file=/dev/stdin",
    ];
    kubectl_with(&args, &patch);
}

/// The versions the app shows: what each is, its weight, its Pods and the ready ones.
fn sides(depth: &RolloutDepth) -> Vec<(VersionRole, Option<u32>, u32, u32)> {
    depth
        .versions
        .iter()
        .map(|side| (side.role, side.weight, side.pod_count, side.ready))
        .collect()
}

const fn pause_at(step: u32) -> Why {
    Why::StepPause { step, until: None }
}

#[test]
fn a_canary_takes_each_order_and_the_cluster_follows() {
    let test = "a_canary_takes_each_order_and_the_cluster_follows";
    if !wants(test, "argo-rollouts") {
        return;
    }
    let ns = "kd-it-canary";
    namespace(ns);
    let steps = json!([
        {"setWeight": 25}, {"pause": {}},
        {"setWeight": 50}, {"pause": {}},
        {"setWeight": 75}, {"pause": {"duration": "1h"}},
    ]);
    let api = Rollout::create(ns, 4, &json!({"canary": {"steps": steps}}));
    let mut session = Session::start();
    session.open_kind(ResourceId::of(GROUP, ROLLOUTS));

    // The first version has nothing to go back to: it follows no step.
    session.wait_cell(&api.key, PHASE, "Healthy");
    let first = api.depth(&mut session, "the first version", |depth| {
        depth.phase == RolloutPhase::Healthy
            && sides(depth) == [(VersionRole::Stable, Some(100), 4, 4)]
    });
    assert!(!first.in_progress && first.by_pods && !first.has_analyses);
    assert_eq!((first.why, first.revision), (None, Some(1)));
    for (order, code) in [
        (RolloutOrder::Promote, Code::WriteRolloutIdle),
        (RolloutOrder::PromoteFull, Code::WriteRolloutIdle),
        (RolloutOrder::Abort, Code::WriteRolloutIdle),
        (RolloutOrder::Retry, Code::WriteRolloutNotAborted),
    ] {
        api.assert_refused(&mut session, order, code);
    }

    // A second version, and its first pause.
    api.change(&json!({"template": template("two")}));
    let paused = api.waits(&mut session, &pause_at(2));
    assert_eq!(paused.phase, RolloutPhase::Paused);
    assert!(paused.in_progress && paused.since.is_some(), "{paused:#?}");
    assert_eq!((paused.step(), paused.actual), (Some((2, 6)), Some(25)));
    assert_eq!(
        sides(&paused),
        [
            (VersionRole::New, Some(25), 1, 1),
            (VersionRole::Stable, Some(75), 3, 3)
        ]
    );
    api.wait_pods(&[("one", 3), ("two", 1)]);
    session.wait_cell(&api.key, PHASE, "Paused");
    session.wait_cell(&api.key, STEP, "2/6");
    session.wait_cell(&api.key, WEIGHT, "25");
    let numbers = api.runs(&mut session, "the numbers", |runs| runs.versions.len() == 2);
    let number = |hash: &str| numbers.revision(hash);
    assert_eq!(number(&paused.versions[0].hash), Some(2));
    assert_eq!(number(&paused.versions[1].hash), Some(1));

    // A third version comes while the popup is open: the one on screen is not promoted.
    let (request, facts) = api.popup(&mut session, RolloutOrder::Promote);
    assert_eq!(facts.revision, Some(2));
    api.change(&json!({"template": template("three")}));
    api.wait_pods(&[("one", 3), ("three", 1)]);
    let answer = session.press(request.request);
    assert_eq!(code_of(&answer), Code::WriteConflict);
    let paused = api.waits(&mut session, &pause_at(2));
    assert_eq!(paused.revision, Some(3));
    assert_eq!(api.says("{.status.currentStepIndex}"), "1", "not promoted");

    // From one pause to the next.
    let facts = api.order(&mut session, RolloutOrder::Promote);
    let step = |from: u32, to: Option<u32>| {
        Some(StepChange {
            from: Some(from),
            to,
            count: 6,
        })
    };
    assert_eq!(
        (facts.step, facts.weight),
        (step(2, Some(3)), Some((25, 50)))
    );
    assert_eq!((facts.stops_at, facts.pods), (Some(4), 4));
    assert!(facts.canary && facts.by_pods);
    api.waits(&mut session, &pause_at(4));
    api.wait_pods(&[("one", 2), ("three", 2)]);
    let facts = api.order(&mut session, RolloutOrder::Promote);
    assert_eq!(
        (facts.step, facts.weight),
        (step(4, Some(5)), Some((50, 75)))
    );
    assert_eq!(facts.stops_at, None, "the last pause ends by itself");
    let timed = api.depth(&mut session, "the pause of one hour", |depth| {
        matches!(depth.why, Some(Why::StepPause { step: 6, .. })) && depth.actual == Some(75)
    });
    let until_then = match timed.why {
        Some(Why::StepPause { until, .. }) => until.expect("it ends by itself"),
        other => unreachable!("{other:?}"),
    };
    assert_eq!(until_then - timed.since.expect("since when"), 3_600_000);
    api.wait_pods(&[("one", 1), ("three", 3)]);

    // An abort gives everything back to the stable version.
    let facts = api.order(&mut session, RolloutOrder::Abort);
    assert_eq!((facts.step, facts.weight), (None, Some((75, 0))));
    let aborted = api.waits(&mut session, &Why::Aborted { by_analysis: false });
    assert_eq!(aborted.phase, RolloutPhase::Degraded);
    assert!(aborted.since.is_some() && aborted.message.is_some());
    assert_eq!(api.says("{.status.abort}"), "true");
    api.wait_pods(&[("one", 4)]);
    session.wait_cell(&api.key, PHASE, "Degraded");
    session.wait_cell(&api.key, WEIGHT, "0");
    for order in [RolloutOrder::Promote, RolloutOrder::Abort] {
        api.assert_refused(&mut session, order, Code::WriteRolloutAborted);
    }

    // A retry begins the steps again.
    let facts = api.order(&mut session, RolloutOrder::Retry);
    assert_eq!(
        facts.step,
        Some(StepChange {
            from: None,
            to: Some(1),
            count: 6
        })
    );
    assert_eq!((facts.weight, facts.stops_at), (Some((0, 25)), Some(2)));
    api.waits(&mut session, &pause_at(2));
    api.wait_pods(&[("one", 3), ("three", 1)]);

    // Held by its spec, as `kubectl argo rollouts pause` does: a promotion takes that away too.
    api.change(&json!({"paused": true}));
    api.assert_refused(
        &mut session,
        RolloutOrder::PromoteFull,
        Code::WriteRolloutHeld,
    );
    api.order(&mut session, RolloutOrder::Promote);
    api.waits(&mut session, &pause_at(4));
    assert_ne!(api.says("{.spec.paused}"), "true");
    api.wait_pods(&[("one", 2), ("three", 2)]);

    // To the end, without the pauses left.
    let facts = api.order(&mut session, RolloutOrder::PromoteFull);
    assert_eq!((facts.step, facts.weight), (step(4, None), Some((50, 100))));
    assert!(facts.stops_at.is_none() && !facts.skips_analyses);
    api.wait_pods(&[("three", 4)]);
    let done = api.depth(&mut session, "the new stable version", |depth| {
        depth.phase == RolloutPhase::Healthy && !depth.in_progress
    });
    assert_eq!((done.why, done.revision), (None, Some(3)));
    assert_eq!(
        api.says("{.status.stableRS}"),
        api.says("{.status.currentPodHash}")
    );

    // A restart replaces each Pod, with the same version. Its time is in seconds, and the
    // controller keeps the Pods created in that very second.
    std::thread::sleep(Duration::from_secs(1));
    let before = api.pods();
    let facts = api.order(&mut session, RolloutOrder::Restart);
    assert_eq!((facts.pods, facts.weight), (4, None));
    until("the new Pods", LONG, || {
        let now = api.pods();
        (now.len() == 4 && now.is_disjoint(&before)).then_some(())
    });
    api.wait_pods(&[("three", 4)]);
    session.end(&[]);
}

/// What somebody typed as an argument of an analysis: the app never shows it.
const ARGUMENT: &str = "kd-it-witness-argument-2f6b";

/// Two metrics: a Job that ends with `code`, and an address nobody answers, that decides
/// nothing (`dryRun`) and whose error quotes the argument.
fn checks(ns: &str, code: u32) {
    let template = json!({
        "apiVersion": "argoproj.io/v1alpha1",
        "kind": "AnalysisTemplate",
        "metadata": {"name": "checks", "namespace": ns},
        "spec": {
            "args": [{"name": "token"}],
            "dryRun": [{"metricName": "closed"}],
            "metrics": [
                {"name": "answers", "provider": {"job": {"spec": {
                    "backoffLimit": 0,
                    "template": {"spec": {
                        "restartPolicy": "Never",
                        "containers": [{
                            "name": "main",
                            "image": "__IMAGE__",
                            "command": ["sh", "-c", format!("sleep 5; exit {code}")],
                        }],
                    }},
                }}}},
                {"name": "closed", "consecutiveErrorLimit": 0, "provider": {"web": {
                    "url": "http://127.0.0.1:1/value?token={{args.token}}",
                    "jsonPath": "{$.value}",
                }}, "successCondition": "result > 0"},
            ],
        },
    });
    apply(&template.to_string());
}

/// A number that is neither good nor bad.
fn number(ns: &str) {
    let web = json!({
        "apiVersion": "v1",
        "kind": "Pod",
        "metadata": {"name": "number", "namespace": ns, "labels": {"app": "number"}},
        "spec": {
            "terminationGracePeriodSeconds": 0,
            "containers": [{
                "name": "main",
                "image": "__IMAGE__",
                "command": ["sh", "-c",
                    "mkdir /tmp/www && echo '{\"value\": 5}' > /tmp/www/value.json && \
                     exec httpd -f -p 8080 -h /tmp/www"],
                "readinessProbe": {"httpGet": {"path": "/value.json", "port": 8080}},
            }],
        },
    });
    let service = json!({
        "apiVersion": "v1",
        "kind": "Service",
        "metadata": {"name": "number", "namespace": ns},
        "spec": {"selector": {"app": "number"}, "ports": [{"port": 80, "targetPort": 8080}]},
    });
    let template = json!({
        "apiVersion": "argoproj.io/v1alpha1",
        "kind": "AnalysisTemplate",
        "metadata": {"name": "number", "namespace": ns},
        "spec": {"metrics": [{
            "name": "value",
            "successCondition": "result > 10",
            "failureCondition": "result < 1",
            "provider": {"web": {
                "url": format!("http://number.{ns}.svc.cluster.local/value.json"),
                "jsonPath": "{$.value}",
            }},
        }]},
    });
    for made in [web, service, template] {
        apply(&made.to_string());
    }
    kubectl(&[
        "-n",
        ns,
        "wait",
        "--for=condition=Ready",
        "pod/number",
        "--timeout=180s",
    ]);
}

#[test]
fn analyses_that_fail_pass_and_do_not_decide() {
    let test = "analyses_that_fail_pass_and_do_not_decide";
    if !wants(test, "argo-rollouts") {
        return;
    }
    let ns = "kd-it-analysis";
    namespace(ns);
    number(ns);
    checks(ns, 1);
    let analysis = |name: &str, args: Value| json!({"analysis": {"templates": [{"templateName": name}], "args": args}});
    let steps = json!([
        {"setWeight": 25}, analysis("checks", json!([{"name": "token", "value": ARGUMENT}])),
        {"setWeight": 50}, analysis("number", json!([])),
        {"setWeight": 75}, {"pause": {}},
    ]);
    let api = Rollout::create(ns, 4, &json!({"canary": {"steps": steps}}));
    let mut session = Session::start();
    session.open_kind(ResourceId::of(GROUP, ROLLOUTS));
    session.wait_cell(&api.key, PHASE, "Healthy");

    // The Job fails: the analysis aborts the version.
    api.change(&json!({"template": template("two")}));
    let running = api.depth(&mut session, "the analysis that runs", |depth| {
        depth.why == Some(Why::Analysis { step: 2 })
    });
    assert!(running.has_analyses);
    let aborted = api.waits(&mut session, &Why::Aborted { by_analysis: true });
    assert_eq!(aborted.phase, RolloutPhase::Degraded);
    api.wait_pods(&[("one", 4)]);
    let read = api.runs(&mut session, "the analysis that failed", |runs| {
        runs.runs.len() == 1 && !runs.moves()
    });
    let failed = &read.runs[0];
    assert_eq!(failed.phase, RunPhase::Failed, "{failed:#?}");
    assert_eq!(failed.moment, RunMoment::Step { step: 2 });
    assert_eq!(failed.templates, ["checks"]);
    assert!(failed.started_at.is_some() && failed.ended_at >= failed.started_at);
    let metric = |name: &str| {
        let mut metrics = failed.metrics.iter();
        let found = metrics.find(|metric| metric.name == name);
        found.unwrap_or_else(|| panic!("no {name} in {failed:#?}"))
    };
    let answers = metric("answers");
    assert_eq!(answers.provider.as_deref(), Some("job"));
    assert_eq!((answers.phase, answers.dry_run), (RunPhase::Failed, false));
    assert_eq!((answers.count, answers.failed, answers.allowed), (1, 1, 0));
    assert_eq!(answers.measurements, [RunPhase::Failed]);
    let closed = metric("closed");
    assert_eq!(closed.provider.as_deref(), Some("web"));
    assert_eq!((closed.phase, closed.dry_run), (RunPhase::Error, true));
    let said = closed.message.as_deref().unwrap_or_default();
    assert!(said.contains("127.0.0.1:1/value?…"), "{closed:#?}");
    let revision = aborted.versions[0].hash.as_str();
    assert_eq!(read.revision(revision), Some(2));

    // It is repaired: the same version passes, then a number that says neither yes nor no.
    checks(ns, 0);
    let facts = api.order(&mut session, RolloutOrder::Retry);
    assert_eq!(facts.weight, Some((0, 25)));
    let undecided = api.waits(&mut session, &Why::Inconclusive { step: Some(4) });
    assert_eq!(undecided.phase, RolloutPhase::Paused);
    let read = api.runs(&mut session, "the three analyses", |runs| {
        runs.runs.len() == 3 && !runs.moves()
    });
    let ended: Vec<_> = read
        .runs
        .iter()
        .map(|run| (run.moment, run.phase))
        .collect();
    assert_eq!(
        ended,
        [
            (RunMoment::Step { step: 4 }, RunPhase::Inconclusive),
            (RunMoment::Step { step: 2 }, RunPhase::Successful),
            (RunMoment::Step { step: 2 }, RunPhase::Failed),
        ]
    );

    // To the end, it would skip the analysis; one step is enough.
    let (_, facts) = api.popup(&mut session, RolloutOrder::PromoteFull);
    assert!(facts.skips_analyses, "{facts:#?}");
    session.send(Command::CancelProtectedAction);
    let facts = api.order(&mut session, RolloutOrder::Promote);
    assert_eq!((facts.weight, facts.stops_at), (Some((50, 75)), Some(6)));
    api.waits(&mut session, &pause_at(6));
    api.wait_pods(&[("one", 1), ("two", 3)]);
    api.order(&mut session, RolloutOrder::Promote);
    api.wait_pods(&[("two", 4)]);
    session.wait_cell(&api.key, PHASE, "Healthy");
    session.end(&[ARGUMENT]);
}

#[test]
fn a_blue_green_switches_its_service_when_it_is_promoted() {
    let test = "a_blue_green_switches_its_service_when_it_is_promoted";
    if !wants(test, "argo-rollouts") {
        return;
    }
    let ns = "kd-it-blue-green";
    namespace(ns);
    for name in ["active", "preview"] {
        let service = json!({
            "apiVersion": "v1",
            "kind": "Service",
            "metadata": {"name": name, "namespace": ns},
            "spec": {"selector": {"app": "api"}, "ports": [{"port": 80}]},
        });
        apply(&service.to_string());
    }
    let strategy = json!({"blueGreen": {
        "activeService": "active", "previewService": "preview", "autoPromotionEnabled": false,
    }});
    let api = Rollout::create(ns, 2, &strategy);
    // The version a Service sends to.
    let sends_to = |service: &str| {
        let path = "{.spec.selector.rollouts-pod-template-hash}";
        field(ns, &format!("service/{service}"), path)
    };
    let mut session = Session::start();
    session.open_kind(ResourceId::of(GROUP, ROLLOUTS));
    session.wait_cell(&api.key, PHASE, "Healthy");

    api.change(&json!({"template": template("two")}));
    let preview = Why::PreviewPause { until: None };
    let paused = api.waits(&mut session, &preview);
    assert_eq!(paused.plan, Plan::BlueGreen);
    assert_eq!(
        (paused.step(), paused.wanted, paused.actual),
        (None, None, None)
    );
    assert_eq!(
        sides(&paused),
        [
            (VersionRole::Preview, Some(0), 2, 2),
            (VersionRole::Active, Some(100), 2, 2)
        ]
    );
    let (two, one) = (&paused.versions[0].hash, &paused.versions[1].hash);
    assert_eq!((&sends_to("preview"), &sends_to("active")), (two, one));

    let facts = api.order(&mut session, RolloutOrder::Promote);
    assert!(!facts.canary && !facts.by_pods && !facts.switched);
    assert_eq!((facts.step, facts.weight, facts.pods), (None, None, 2));
    until("the switch", LONG, || {
        (sends_to("active") == *two).then_some(())
    });
    let done = api.depth(&mut session, "the switch", |depth| {
        depth.phase == RolloutPhase::Healthy && !depth.in_progress
    });
    assert_eq!(done.versions[0].role, VersionRole::Active);
    assert_eq!(done.versions[0].hash, *two);
    // The old Pods stay a moment after the switch, then go.
    api.wait_pods(&[("two", 2)]);

    // A third version is aborted before the switch, then promoted.
    api.change(&json!({"template": template("three")}));
    let paused = api.waits(&mut session, &preview);
    let three = &paused.versions[0].hash;
    api.order(&mut session, RolloutOrder::Abort);
    api.waits(&mut session, &Why::Aborted { by_analysis: false });
    assert_eq!(sends_to("active"), *two, "never switched");
    api.order(&mut session, RolloutOrder::Retry);
    api.waits(&mut session, &preview);
    api.order(&mut session, RolloutOrder::PromoteFull);
    until("the second switch", LONG, || {
        (sends_to("active") == *three).then_some(())
    });
    session.wait_cell(&api.key, PHASE, "Healthy");
    api.wait_pods(&[("three", 2)]);
    session.end(&[]);
}

#[test]
fn a_rollout_whose_pods_come_from_a_deployment() {
    let test = "a_rollout_whose_pods_come_from_a_deployment";
    if !wants(test, "argo-rollouts") {
        return;
    }
    let ns = "kd-it-workload-ref";
    namespace(ns);
    let deployment = json!({
        "apiVersion": "apps/v1",
        "kind": "Deployment",
        "metadata": {"name": "source", "namespace": ns},
        "spec": {
            "replicas": 0,
            "selector": {"matchLabels": {"app": "api"}},
            "template": template("one"),
        },
    });
    apply(&deployment.to_string());
    let api = Rollout::of(
        ns,
        json!({
            "replicas": 2,
            "workloadRef": {"apiVersion": "apps/v1", "kind": "Deployment", "name": "source"},
            "strategy": {"canary": {"steps": [{"setWeight": 50}, {"pause": {}}]}},
        }),
    );
    let mut session = Session::start();
    session.open_kind(ResourceId::of(GROUP, ROLLOUTS));
    session.wait_cell(&api.key, PHASE, "Healthy");
    let first = api.depth(&mut session, "the first version", |depth| {
        depth.phase == RolloutPhase::Healthy
            && sides(depth) == [(VersionRole::Stable, Some(100), 2, 2)]
    });
    let source = ("Deployment".to_string(), "source".to_string());
    assert_eq!(first.workload, Some(source));
    assert_eq!(first.versions[0].images.len(), 1, "its Pods say it");

    // The Deployment changes: the Rollout follows.
    change(
        ns,
        "deployment/source",
        &json!({"template": template("two")}),
    );
    api.waits(&mut session, &pause_at(2));
    api.wait_pods(&[("one", 1), ("two", 1)]);
    api.order(&mut session, RolloutOrder::Promote);
    api.wait_pods(&[("two", 2)]);
    session.wait_cell(&api.key, PHASE, "Healthy");
    session.end(&[]);
}
