//! One rule, one engine, one exception, one refusal at a time.

use super::super::exception::{condition, covers_of_conditions, exception_of};
use super::super::kyverno::read_exception;
use super::super::wire::stands_for;
use super::super::{also_covered, engine, refused_by, starters};
use super::*;
use crate::confirmed::WriteObject;
use crate::create::read_manifests;
use crate::scans::Runs;

fn part_modes(rule: &Definition) -> Vec<(&str, Option<PolicyMode>)> {
    rule.parts
        .iter()
        .map(|part| (part.name.as_str(), part.mode))
        .collect()
}

#[test]
fn a_policy_of_the_first_family_has_the_mode_of_its_actions() {
    use PolicyMode::{Block, Observe, Warn};
    for (action, warns, mode) in [
        ("Enforce", false, Block),
        ("enforce", true, Block),
        ("Audit", false, Observe),
        ("audit", true, Warn),
    ] {
        let policy = with(
            cluster_policy("labels", action),
            json!({"spec": {"emitWarning": warns}}),
        );
        assert_eq!(
            read(&policy).stance,
            PolicyStance::One(mode),
            "{action} {warns}"
        );
    }
    let rule = read(&cluster_policy("labels", "Audit"));
    assert_eq!(rule.does, PolicyDoes::Checks);
    assert_eq!(
        rule.says, "",
        "no description, and each part says another thing"
    );
    assert_eq!(rule.offers, PolicyMode::ALL);
    assert_eq!(rule.health, PolicyHealth::Ready);
    assert!(rule.tolerates && rule.background);
    assert_eq!(rule.targets.kinds, ["Pod", "Service"]);
    assert_eq!(rule.targets.excluded, ["kube-system"]);
    assert!(!rule.targets.narrowed);

    // Without the field, the engine observes; an older one cannot warn.
    let mut older = cluster_policy("labels", "Audit");
    let spec = older["spec"].as_object_mut().expect("a spec");
    spec.remove("validationFailureAction");
    spec.remove("emitWarning");
    let rule = read(&older);
    assert_eq!(rule.stance, PolicyStance::One(Observe));
    assert_eq!(rule.offers, [Block, Observe]);
}

/// The message of one part says nothing of who breaks another one.
#[test]
fn a_rule_without_a_description_says_what_all_its_parts_say() {
    let team = "the label team is missing";
    let mut one = cluster_policy("labels", "Audit");
    one["spec"]["rules"][1]["validate"]["message"] = json!(team);
    assert_eq!(read(&one).says, team, "twice the same");
    one["spec"]["rules"][1]["validate"]["message"] = Value::Null;
    assert_eq!(read(&one).says, team, "the other one says nothing");

    let mut new = validating_policy("host", json!(["Audit"]));
    let own = json!({"expression": "object.spec.hostPID != true", "message": "no host PID"});
    let list = new["spec"]["validations"].as_array_mut().expect("a list");
    list.push(own);
    assert_eq!(read(&new).says, "");
}

#[test]
fn a_policy_can_have_two_modes_and_others_in_some_namespaces() {
    use PolicyMode::{Block, Observe};
    let mut policy = cluster_policy("labels", "Audit");
    policy["spec"]["rules"][1]["validate"]["failureAction"] = json!("Enforce");
    policy["spec"]["rules"][1]["validate"]["failureActionOverrides"] =
        json!([{"action": "Audit", "namespaces": ["dev-*"]}]);
    policy["spec"]["validationFailureActionOverrides"] = json!([
        {"action": "enforce", "namespaces": ["prod"],
            "namespaceSelector": {"matchLabels": {"tier": "1"}}}]);
    let rule = read(&policy);
    assert_eq!(rule.stance, PolicyStance::Mixed(Block));
    assert_eq!(rule.stance.strongest(), Some(Block));
    assert_eq!(
        part_modes(&rule),
        [("team", Some(Observe)), ("owner", Some(Block))]
    );
    let overrides: Vec<_> = rule
        .overrides
        .iter()
        .map(|own| (own.mode, own.namespaces.join(","), own.by_labels))
        .collect();
    assert_eq!(
        overrides,
        [
            (Block, "prod".to_string(), true),
            (Observe, "dev-*".to_string(), false)
        ]
    );
}

#[test]
fn what_changes_or_creates_has_no_mode_and_an_unknown_one_is_said() {
    let mut policy = cluster_policy("defaults", "Enforce");
    policy["spec"]["rules"] = json!([{"name": "add", "match": {"any": []},
        "mutate": {"patchStrategicMerge": {}}}]);
    let rule = read(&policy);
    assert_eq!(
        (rule.does, &rule.stance),
        (PolicyDoes::Changes, &PolicyStance::None)
    );
    assert_eq!(
        (rule.fixed, rule.offers.len()),
        (Some(ModeFixed::NoMode), 0)
    );

    let rule = read(&cluster_policy("labels", "Shout"));
    assert_eq!(rule.stance, PolicyStance::Other("Shout".to_string()));
    assert_eq!(rule.fixed, Some(ModeFixed::Unknown));

    // It only looks at what exists: it could block nothing.
    let later = with(
        cluster_policy("labels", "Enforce"),
        json!({"spec": {"admission": false}}),
    );
    assert_eq!(read(&later).fixed, Some(ModeFixed::OnlyLater));
}

#[test]
fn a_policy_kyverno_does_not_apply_any_more_blocks_nothing() {
    let old = with(
        cluster_policy("labels", "Enforce"),
        json!({"status": {"conditions": [{"type": "Ready", "status": "False",
            "reason": "Unsupported", "message": "policy is not enforced: legacy"}]}}),
    );
    let rule = read(&old);
    assert_eq!(rule.health, PolicyHealth::NotApplied);
    assert_eq!(
        (rule.fixed, rule.offers.len()),
        (Some(ModeFixed::NotApplied), 0)
    );

    let broken = with(
        cluster_policy("labels", "Enforce"),
        json!({"status": {"conditions": [{"type": "Ready", "status": "False",
            "reason": "Failed", "message": "a variable is not defined"}]}}),
    );
    let why = PolicyHealth::NotReady("a variable is not defined".to_string());
    assert_eq!(read(&broken).health, why);
    let mut silent = cluster_policy("labels", "Enforce");
    silent["status"] = json!({});
    assert_eq!(read(&silent).health, PolicyHealth::Silent);
}

#[test]
fn a_policy_of_the_second_family_has_the_strongest_of_its_actions() {
    use PolicyMode::{Block, Observe, Warn};
    for (actions, mode) in [
        (json!([]), Block),
        (Value::Null, Block),
        (json!(["Deny"]), Block),
        (json!(["Audit", "Deny"]), Block),
        (json!(["Warn", "Audit"]), Warn),
        (json!(["Audit"]), Observe),
    ] {
        let rule = read(&validating_policy("host", actions.clone()));
        assert_eq!(rule.stance, PolicyStance::One(mode), "{actions}");
    }
    let rule = read(&validating_policy("host", json!(["Audit"])));
    assert_eq!(rule.says, "the network of the Node is not for Pods");
    assert_eq!(rule.targets.kinds, ["pods"]);
    assert_eq!(rule.health, PolicyHealth::Ready);
    assert!(rule.background && !rule.tolerates);

    let off = with(
        validating_policy("host", json!(["Deny"])),
        json!({
            "spec": {"evaluation": {"background": {"enabled": false}}},
            "status": {"conditionStatus": {"ready": false, "conditions": [
                {"type": "PolicyCached", "status": "False", "message": "undeclared reference"}]}},
        }),
    );
    let rule = read(&off);
    assert!(!rule.background);
    let why = PolicyHealth::NotReady("undeclared reference".to_string());
    assert_eq!(rule.health, why);

    let mut changes = validating_policy("defaults", json!([]));
    changes["kind"] = json!("MutatingPolicy");
    let rule = read(&changes);
    assert_eq!(
        (rule.does, rule.stance),
        (PolicyDoes::Changes, PolicyStance::None)
    );
}

#[test]
fn a_constraint_refuses_unless_it_says_otherwise() {
    use PolicyMode::{Block, Observe, Warn};
    for (action, mode) in [("deny", Block), ("warn", Warn), ("dryrun", Observe)] {
        let rule = read(&constraint("team", action));
        assert_eq!(rule.stance, PolicyStance::One(mode));
        assert_eq!(rule.offers, PolicyMode::ALL);
    }
    let mut silent = constraint("team", "deny");
    silent["spec"]
        .as_object_mut()
        .expect("a spec")
        .remove("enforcementAction");
    assert_eq!(read(&silent).stance, PolicyStance::One(Block));
    let odd = read(&constraint("team", "shout"));
    assert_eq!(odd.stance, PolicyStance::Other("shout".to_string()));

    let scoped = with(
        constraint("team", "scoped"),
        json!({"spec": {"scopedEnforcementActions": [
            {"action": "warn", "enforcementPoints": [{"name": "validation.gatekeeper.sh"}]},
            {"action": "deny", "enforcementPoints": [{"name": "gator.gatekeeper.sh"}]}]}}),
    );
    let rule = read(&scoped);
    assert_eq!(
        rule.stance,
        PolicyStance::Mixed(Warn),
        "what comes is only warned of"
    );
    assert_eq!(
        (rule.fixed, rule.offers.len()),
        (Some(ModeFixed::ByPlace), 0)
    );
    assert_eq!(
        part_modes(&rule),
        [
            ("validation.gatekeeper.sh", Some(Warn)),
            ("gator.gatekeeper.sh", Some(Block))
        ]
    );
    let later = with(
        constraint("team", "scoped"),
        json!({"spec": {"scopedEnforcementActions": [
            {"action": "deny", "enforcementPoints": [{"name": "audit.gatekeeper.sh"},
                {"name": "gator.gatekeeper.sh"}]}]}}),
    );
    assert_eq!(read(&later).stance, PolicyStance::Mixed(Observe));
}

#[test]
fn a_constraint_is_said_by_its_model_and_fails_with_it() {
    let (kind, model) = super::super::gatekeeper::read_template(&template()).expect("a model");
    let templates = [(kind.clone(), model.clone())].into_iter().collect();
    let read = |object: &Value, templates| {
        super::super::gatekeeper::read_constraint(object, &kind, templates).expect("a rule")
    };
    let rule = read(&constraint("team", "deny"), &templates);
    assert_eq!(rule.title, "Required labels");
    assert_eq!(rule.says, "Requires resources to contain specified labels.");
    assert_eq!(rule.health, PolicyHealth::Ready);
    assert_eq!(rule.targets.excluded, ["kube-system"]);
    assert_eq!(rule.excluded, [("kube-system".to_string(), String::new())]);

    let own = with(
        constraint("team", "deny"),
        json!({"metadata": {"annotations": {"description": "Who to call."}}}),
    );
    assert_eq!(read(&own, &templates).says, "Who to call.");

    let failed = with(
        template(),
        json!({"status": {"created": false, "byPod": [
            {"id": "a", "errors": [{"code": "ingest_error", "message": "rego_parse_error"}]}]}}),
    );
    let (kind, failed) = super::super::gatekeeper::read_template(&failed).expect("a model");
    let templates = [(kind, failed)].into_iter().collect();
    let why = PolicyHealth::NotReady("rego_parse_error".to_string());
    assert_eq!(read(&constraint("team", "deny"), &templates).health, why);
}

#[test]
fn who_applied_a_rule_would_undo_a_change() {
    let of = |metadata: Value| {
        read(&with(
            constraint("team", "deny"),
            json!({"metadata": metadata}),
        ))
        .manager
    };
    assert_eq!(of(json!({})), None);
    let argo = json!({"annotations":
        {"argocd.argoproj.io/tracking-id": "policies:constraints.gatekeeper.sh/K:x/team"}});
    let application = Some("policies".to_string());
    assert_eq!(of(argo), Some(PolicyManager::ArgoCd { application }));
    let flux = json!({"labels": {"kustomize.toolkit.fluxcd.io/name": "cluster"}});
    let name = "cluster".to_string();
    assert_eq!(of(flux), Some(PolicyManager::Flux { name }));
    let helm = json!({"annotations": {"meta.helm.sh/release-name": "policies"}});
    let release = "policies".to_string();
    assert_eq!(of(helm), Some(PolicyManager::Helm { release }));
}

#[test]
fn the_settings_of_kyverno_say_where_it_takes_exceptions_from() {
    use ExceptionPlace::{Anywhere, In, NoNamespace, Off, Unknown};
    let of = |version: &str, args: &[&str]| {
        let deployment = kyverno_deployment("admission-controller", version, args);
        let engine = engine::read_engine(PolicyTool::Kyverno, &[deployment]);
        (engine.exceptions, engine.exceptions_old)
    };
    let both = |place: ExceptionPlace| (place.clone(), place);
    let on = "--enablePolicyException=true";
    assert_eq!(of("v1.19.2", &["--enablePolicyException=false"]), both(Off));
    assert_eq!(of("v1.19.2", &["-v=2"]), both(Off), "off by default");
    assert_eq!(of("v1.12.0", &["-v=2"]), (Anywhere, NoNamespace));
    assert_eq!(of("v1.9.0", &[]), both(Unknown));
    assert_eq!(of("v1.19.2", &[on]), (Anywhere, NoNamespace));
    assert_eq!(
        of("v1.19.2", &["--enablePolicyException"]),
        (Anywhere, NoNamespace)
    );
    assert_eq!(
        of("v1.19.2", &[on, "--exceptionNamespace=*"]),
        both(Anywhere)
    );
    let named = both(In("security".to_string()));
    assert_eq!(of("v1.19.2", &[on, "--exceptionNamespace=security"]), named);
    assert_eq!(
        of("v1.19.2", &[on, "-exceptionNamespace", "security"]),
        named
    );
    assert_eq!(
        of("v1.19.2", &["--enablePolicyException=$(TAKES)"]),
        both(Unknown)
    );
}

#[test]
fn the_deployments_say_which_part_of_an_engine_runs() {
    let mut stopped = kyverno_deployment("reports-controller", "v1.19.2", &[]);
    stopped["status"]["readyReplicas"] = json!(0);
    let other = with(
        kyverno_deployment("admission-controller", "v9", &[]),
        json!({"spec": {"template": {"spec": {"containers": [{"image": "acme/other:1"}]}}}}),
    );
    let running = kyverno_deployment("admission-controller", "v1.19.2", &[]);
    let engine = engine::read_engine(PolicyTool::Kyverno, &[other, running, stopped]);
    assert_eq!(engine.version.as_deref(), Some("1.19.2"));
    assert_eq!(engine.namespace.as_deref(), Some("kyverno"));
    assert_eq!((engine.guards, engine.looks), (Some(true), Some(false)));

    // The tag of its image is not a number.
    let latest = with(
        kyverno_deployment("admission-controller", "latest", &[]),
        json!({"metadata": {"labels": {"app.kubernetes.io/version": "v1.18.0"}}}),
    );
    let engine = engine::read_engine(PolicyTool::Kyverno, &[latest]);
    assert_eq!(engine.version.as_deref(), Some("1.18.0"), "from its label");
    // The tag of a build: a commit can start with a digit.
    let build = with(
        kyverno_deployment("admission-controller", "4f3c2a1", &[]),
        json!({"metadata": {"labels": {"app.kubernetes.io/version": "v1.18.0"}}}),
    );
    let engine = engine::read_engine(PolicyTool::Kyverno, &[build]);
    assert_eq!(engine.version.as_deref(), Some("1.18.0"), "from its label");

    let parts = [
        gatekeeper_deployment("controller-manager", 3),
        gatekeeper_deployment("audit-controller", 0),
    ];
    let engine = engine::read_engine(PolicyTool::Gatekeeper, &parts);
    assert_eq!(engine.version.as_deref(), Some("3.24.0"), "from its image");
    assert_eq!((engine.guards, engine.looks), (Some(true), Some(false)));
    let none = engine::read_engine(PolicyTool::Gatekeeper, &[]);
    assert_eq!((none.guards, none.looks, none.version), (None, None, None));
    // A constraint holds its own exceptions, whatever is known of the engine.
    assert_eq!(none.exceptions, ExceptionPlace::Anywhere);
}

// ---------------------------------------------------------------- the exceptions

fn rule_object(group: &str, kind: &str, namespace: Option<&str>) -> WriteObject {
    WriteObject {
        group: group.to_string(),
        version: "v1".to_string(),
        plural: "x".to_string(),
        namespace: namespace.map(str::to_string),
        name: "host-network".to_string(),
        uid: UID.to_string(),
        kind_name: kind.to_string(),
    }
}

fn target(workload: Option<(&str, &str)>) -> ExceptionFor {
    ExceptionFor {
        namespace: "shop".to_string(),
        workload: workload.map(|(kind, name)| (kind.to_string(), name.to_string())),
    }
}

/// The page names them by their Node, and Kubernetes ends their name with it.
#[test]
fn an_exception_for_the_static_pods_of_a_node_covers_them() {
    let mut state = shop();
    state.upsert_pod(pod("etcd-worker-1", Some(("Node", "worker-1"))));
    let top = Runs::of(&state, &[]).top(Some("shop"), "Pod", "etcd-worker-1");
    let (kind, name) = top.expect("it runs");
    assert_eq!((kind.as_str(), name.as_str()), ("Node", "worker-1"));

    let rule = rule_object(KYVERNO_OLD_GROUP, "ClusterPolicy", None);
    let made = exception_of(&rule, "v2", "shop", &target(Some((&kind, &name))), "why");
    let (_, object) = made.expect("an exception");
    let names = object["spec"]["match"]["any"][1]["resources"]["names"].clone();
    let names: Vec<String> = serde_json::from_value(names).expect("names");
    let covers = |pod: &str| names.iter().any(|pattern| stands_for(pattern, pod));
    assert!(covers("etcd-worker-1"), "{names:?}");
    assert!(!covers("etcd-worker-10") && !covers("db-0"), "{names:?}");
}

#[test]
fn an_exception_the_app_writes_is_read_again_in_words() {
    let targets = [
        target(None),
        target(Some(("Node", "worker-1"))),
        target(Some(("Deployment", "api.v2"))),
        target(Some(("StatefulSet", "db"))),
        target(Some(("CronJob", "nightly"))),
        target(Some(("Pod", "debug"))),
    ];
    for (group, kind, version) in [
        (KYVERNO_GROUP, "ValidatingPolicy", "v1"),
        (KYVERNO_OLD_GROUP, "ClusterPolicy", "v2"),
    ] {
        let rule = rule_object(group, kind, None);
        let family = PolicyFamily::of_group(group).expect("a family");
        for target in &targets {
            let reason = "waits for\n the new driver ";
            let (new, object) =
                exception_of(&rule, version, "security", target, reason).expect("an exception");
            assert_eq!(object["apiVersion"], format!("{group}/{version}"));
            assert_eq!(
                (new.group.as_str(), new.namespace.as_str()),
                (group, "security")
            );
            let read = read_exception(&object, family).expect("an exception");
            let covers = match &target.workload {
                Some((kind, name)) => ExceptionCovers::Workload {
                    namespace: "shop".to_string(),
                    kind: kind.clone(),
                    name: name.clone(),
                },
                None => ExceptionCovers::Namespaces {
                    namespaces: vec!["shop".to_string()],
                },
            };
            assert_eq!(read.covers, covers, "{object}");
            assert_eq!(read.reason, "waits for the new driver");
            assert_eq!(read.rules.len(), 1);
            assert_eq!(read.rules[0].name, "host-network");
        }
    }
}

#[test]
fn an_exception_is_for_its_workload_and_no_other() {
    // The one of the second family asks who made the Pod.
    let made = condition(&target(Some(("Deployment", "api")))).expect("a condition");
    assert!(
        made.contains("owner.name.matches('^api-[a-z0-9]+$')"),
        "{made}"
    );
    assert!(made.starts_with("object != null && has(object.metadata.namespace)"));
    assert!(
        made.contains("has(object.metadata.ownerReferences) &&"),
        "{made}"
    );
    assert_eq!(
        condition(&target(Some(("Deployment", "a' || true || '")))),
        None
    );

    // The one of the first family only has names.
    let old = rule_object(KYVERNO_OLD_GROUP, "Policy", Some("shop"));
    let api = target(Some(("Deployment", "api")));
    let (new, object) = exception_of(&old, "v2", "shop", &api, "why").expect("an exception");
    assert_eq!(new.name, "policy.shop.host-network.shop.deployment.api");
    assert_eq!(
        object["spec"]["exceptions"][0]["policyName"],
        "shop/host-network"
    );
    let names = object["spec"]["match"]["any"][1]["resources"]["names"].clone();
    let names: Vec<String> = serde_json::from_value(names).expect("names");
    let covers = |pod: &str| names.iter().any(|pattern| stands_for(pattern, pod));
    assert!(covers("api-5d8f7c9b6-xk2lp") && covers("api-7d9f8c6b54-xk2lp"));
    assert!(!covers("api-gateway-6b7d9f8c5-aaaaa") && !covers("api"));

    // A Deployment whose name ends like the hash of a revision cannot be told apart.
    let mut state = shop();
    assert_eq!(also_covered(&state, &api), Vec::<String>::new());
    state.upsert_pod(pod(
        "api-frontend1-abcde",
        Some(("DaemonSet", "api-frontend1")),
    ));
    assert_eq!(also_covered(&state, &api), ["DaemonSet api-frontend1"]);
}

#[test]
fn the_exceptions_of_two_rules_never_have_the_same_name() {
    let name = |rule: WriteObject, namespace: &str| {
        let target = ExceptionFor {
            namespace: namespace.to_string(),
            workload: None,
        };
        let made = exception_of(&rule, "v1", "security", &target, "why");
        made.expect("an exception").0.name
    };
    let called = |name: &str| WriteObject {
        name: name.to_string(),
        ..rule_object(KYVERNO_OLD_GROUP, "ClusterPolicy", None)
    };
    let names = || {
        [
            name(
                rule_object(KYVERNO_OLD_GROUP, "ClusterPolicy", None),
                "shop",
            ),
            name(
                rule_object(KYVERNO_OLD_GROUP, "Policy", Some("shop")),
                "shop",
            ),
            name(
                rule_object(KYVERNO_OLD_GROUP, "Policy", Some("web")),
                "shop",
            ),
            name(rule_object(KYVERNO_GROUP, "ValidatingPolicy", None), "shop"),
            name(
                rule_object(KYVERNO_GROUP, "ImageValidatingPolicy", None),
                "shop",
            ),
            name(called("a-b"), "c"),
            name(called("a"), "b-c"),
        ]
    };
    let different: std::collections::BTreeSet<String> = names().into_iter().collect();
    assert_eq!(different.len(), names().len(), "{different:?}");
    // The same exception has the same name: the server refuses to make it twice.
    assert_eq!(names(), names());
}

#[test]
fn the_labels_that_pick_the_namespaces_of_a_rule_are_not_all_of_them() {
    let picks = json!({"matchLabels": {"tier": "1"}});
    let old = |matched: Value| {
        let mut policy = cluster_policy("labels", "Audit");
        policy["spec"]["rules"] = json!([{"name": "team", "match": {"any": matched},
            "validate": {"message": "the label team is missing"}}]);
        read(&policy).targets
    };
    let new = with(
        validating_policy("host", json!(["Audit"])),
        json!({"spec": {"matchConstraints": {"namespaceSelector": picks}}}),
    );
    let gatekeeper = |matched: Value| {
        let more = json!({"spec": {"match": matched}});
        read(&with(constraint("team", "deny"), more)).targets
    };
    let by_labels = json!({"resources": {"kinds": ["Pod"], "namespaceSelector": picks}});
    for targets in [
        old(json!([by_labels])),
        read(&new).targets,
        gatekeeper(json!({"namespaceSelector": picks})),
    ] {
        assert!(targets.by_labels && !targets.narrowed, "{targets:?}");
        assert!(targets.namespaces.is_empty(), "{targets:?}");
    }

    // One part of the rule is enough to reach them all.
    let all = json!({"resources": {"kinds": ["Service"]}});
    let every = old(json!([by_labels, all]));
    assert!(!every.by_labels && !every.narrowed, "{every:?}");
    let shop = json!({"resources": {"kinds": ["Pod"], "namespaces": ["shop"]}});
    let some = old(json!([by_labels, shop]));
    assert_eq!(
        (some.by_labels, some.namespaces),
        (true, vec!["shop".to_string()])
    );

    // Names and labels at once: the labels narrow the names.
    let both = json!({"resources": {"kinds": ["Pod"], "namespaces": ["shop"],
        "namespaceSelector": picks}});
    for targets in [
        old(json!([both])),
        gatekeeper(json!({"namespaces": ["shop"], "namespaceSelector": picks})),
    ] {
        assert!(!targets.by_labels && targets.narrowed, "{targets:?}");
        assert_eq!(targets.namespaces, ["shop"]);
    }
}

#[test]
fn the_entries_of_all_hold_together() {
    let of = |matched: Value, excluded: Value| {
        let mut policy = cluster_policy("labels", "Audit");
        policy["spec"]["rules"] = json!([{"name": "team", "match": matched,
            "exclude": excluded, "validate": {"message": "the label team is missing"}}]);
        read(&policy).targets
    };
    let pods = json!({"resources": {"kinds": ["Pod"]}});
    let shop = json!({"resources": {"namespaces": ["shop"]}});
    let both = of(json!({"all": [pods, shop]}), Value::Null);
    assert_eq!(both.kinds, ["Pod"]);
    assert_eq!(both.namespaces, ["shop"], "not everywhere");
    assert!(both.narrowed);
    let either = of(json!({"any": [pods, shop]}), Value::Null);
    assert_eq!(either.namespaces, Vec::<String>::new());
    let alone = json!({"resources": {"kinds": ["Pod"], "namespaces": ["shop"]}});
    let one = of(json!({"all": [alone]}), Value::Null);
    assert_eq!(one.namespaces, ["shop"]);
    assert!(!one.narrowed);

    // Only what this account makes in the namespace is left out, not the namespace.
    let account = json!({"subjects": [{"kind": "User", "name": "jo"}]});
    let some = of(json!({"any": [pods]}), json!({"all": [shop, account]}));
    assert_eq!(some.excluded, Vec::<String>::new());
    assert!(some.narrowed);
    let whole = of(json!({"any": [pods]}), json!({"all": [shop]}));
    assert_eq!(whole.excluded, ["shop"]);
    assert!(!whole.narrowed);
}

#[test]
fn an_exception_somebody_else_wrote_is_said_only_when_it_is_understood() {
    let new = |spec: Value| covers_of_conditions(&json!({"spec": spec}));
    assert_eq!(new(json!({})), ExceptionCovers::Everything);
    let written = json!({"matchConditions": [
        {"name": "x", "expression": "object.metadata.name == 'skipped'"}]});
    assert_eq!(new(written), ExceptionCovers::Written);
    let images = json!({"images": ["ghcr.io/legacy/*"]});
    assert_eq!(new(images), ExceptionCovers::Written);

    let old = |block: Value| {
        let object = json!({"metadata": {"name": "e", "namespace": "shop"}, "spec": {
            "exceptions": [{"policyName": "shop/labels", "ruleNames": ["team"]},
                {"policyName": "host", "ruleNames": ["*"]}],
            "match": block}});
        read_exception(&object, PolicyFamily::KyvernoOld).expect("an exception")
    };
    let named = old(json!({"any": [{"resources":
        {"kinds": ["Pod", "Deployment"], "namespaces": ["delta"], "names": ["important-*"]}}]}));
    let covers = ExceptionCovers::Named {
        kinds: vec!["Pod".to_string(), "Deployment".to_string()],
        namespaces: vec!["delta".to_string()],
        names: vec!["important-*".to_string()],
    };
    assert_eq!(named.covers, covers);
    let rules: Vec<_> = named
        .rules
        .iter()
        .map(|rule| (rule.namespace.as_deref(), rule.name.as_str()))
        .collect();
    assert_eq!(rules, [(Some("shop"), "labels"), (None, "host")]);
    for more in [
        json!({"selector": {"matchLabels": {"a": "b"}}}),
        json!({"name": "web-*"}),
        json!({"operations": ["DELETE"]}),
    ] {
        let narrowed = old(json!({"any": [{"resources": more}]}));
        assert_eq!(narrowed.covers, ExceptionCovers::Written, "{more}");
    }
    // The entries of `all` hold together: it is not every Pod.
    let pods = json!({"resources": {"kinds": ["Pod"]}});
    let delta = json!({"resources": {"namespaces": ["delta"]}});
    let both = old(json!({"all": [pods, delta]}));
    assert_eq!(both.covers, ExceptionCovers::Written);
    let one = old(json!({"all": [delta]}));
    let namespaces = vec!["delta".to_string()];
    assert_eq!(one.covers, ExceptionCovers::Namespaces { namespaces });
}

#[test]
fn a_star_is_any_text_and_a_question_mark_one_character() {
    for (pattern, name, stands) in [
        ("*", "", true),
        ("kube-*", "kube-system", true),
        ("*-system", "kube-system", true),
        ("a*b*c", "axxbxxbc", true),
        ("a?c", "abc", true),
        ("a?c", "ac", false),
        ("kube", "kube-system", false),
        ("", "x", false),
    ] {
        assert_eq!(stands_for(pattern, name), stands, "{pattern} {name}");
    }
}

// ---------------------------------------------------------------- a refusal

#[test]
fn a_refusal_names_the_rules_behind_it() {
    let names = |message: &str| -> Vec<String> {
        refused_by(message)
            .into_iter()
            .map(|rule| rule.name)
            .collect()
    };
    let old = "Error creating: admission webhook \"validate.kyverno.svc-fail\" denied the request: \
        \n\nresource Pod/shop/api-1 was blocked due to the following policies \n\n\
        require-labels:\n  team: 'validation error: the label team is missing. rule team failed'\n\
        disallow-latest:\n  tag: 'validation error: no tag'\n";
    assert_eq!(names(old), ["require-labels", "disallow-latest"]);
    let on_one_line = old.split_whitespace().collect::<Vec<_>>().join(" ");
    assert_eq!(names(&on_one_line), ["require-labels"]);
    let new = "admission webhook \"vpol.validate.kyverno.svc-fail\" denied the request: \
        Policy host-network failed: the network of the Node is not for Pods";
    assert_eq!(names(new), ["host-network"]);
    let gatekeeper = "admission webhook \"validation.gatekeeper.sh\" denied the request: \
        [must-have-team] you must provide labels: {\"team\"}\n[no-latest] [x] no tag";
    let found = refused_by(gatekeeper);
    assert!(found.iter().all(|rule| rule.tool == PolicyTool::Gatekeeper));
    assert_eq!(names(gatekeeper), ["must-have-team", "no-latest"]);
    for other in [
        "admission webhook \"vault.hashicorp.com\" denied the request: [x] no",
        "exceeded quota: compute",
        "admission webhook \"validate.kyverno.svc-fail\" denied the request: ",
        "",
    ] {
        assert_eq!(refused_by(other), [], "{other}");
    }
}

// ---------------------------------------------------------------- the rules to start from

#[test]
fn a_rule_to_start_from_only_observes_and_is_read_by_the_app() {
    for family in [
        PolicyFamily::Kyverno,
        PolicyFamily::KyvernoOld,
        PolicyFamily::Gatekeeper,
    ] {
        let ids: Vec<&str> = starters(family).map(|starter| starter.id).collect();
        assert_eq!(ids, super::super::STARTERS, "{family:?}");
        for starter in starters(family) {
            let text = starter.rule.unwrap_or(starter.yaml);
            let manifests = read_manifests(text).expect("a manifest");
            let [manifest] = manifests.as_slice() else {
                panic!("one object: {text}")
            };
            let object = with(manifest.object.clone(), json!({"metadata": {"uid": UID}}));
            let rule = read(&object);
            assert_eq!(rule.family, family);
            assert_eq!(
                rule.stance,
                PolicyStance::One(PolicyMode::Observe),
                "{text}"
            );
            assert_eq!(starter.makes.is_some(), family == PolicyFamily::Gatekeeper);
            if let Some(kind) = starter.makes {
                assert_eq!(rule.kind, kind);
                let model = read_manifests(starter.yaml).expect("a manifest");
                let read = super::super::gatekeeper::read_template(&model[0].object);
                assert_eq!(read.expect("a model").0, kind);
                assert_eq!(model[0].name, kind.to_ascii_lowercase());
                assert!(
                    !starter.is_ready(&served(false, true)),
                    "the model goes first"
                );
            } else {
                assert!(!rule.title.is_empty() && !rule.says.is_empty(), "{text}");
            }
        }
    }
}
