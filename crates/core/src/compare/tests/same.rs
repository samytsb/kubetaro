//! What must not be said to be the same: each test is two objects that look alike.

use super::*;

/// The lines of two Pods, from what differs in their `spec`.
fn pods(left: Value, right: Value) -> Vec<String> {
    let of = |spec: Value| {
        deployment("api", |own| {
            let pod = own["spec"]["template"]["spec"].as_object_mut();
            let spec = spec.as_object().expect("a spec").clone();
            pod.expect("a Pod").extend(spec);
        })
    };
    lines_of(DEPLOYMENT, of(left), of(right))
}

/// The lines of two containers, from what differs in them.
fn containers(left: Value, right: Value) -> Vec<String> {
    let of = |fields: Value| {
        container(|own| {
            let fields = fields.as_object().expect("fields").clone();
            own.as_object_mut().expect("a container").extend(fields);
        })
    };
    lines_of(DEPLOYMENT, of(left), of(right))
}

fn external(spec: Value) -> Value {
    json!({"metadata": {"name": "db"}, "spec": spec})
}

fn ingress(spec: Value) -> Value {
    json!({"metadata": {"name": "shop"}, "spec": spec})
}

fn route(host: &str, path: &str, kind: &str, to: &str) -> Value {
    let backend = json!({"service": {"name": to, "port": {"number": 80}}});
    json!({"host": host, "http": {"paths": [
        {"path": path, "pathType": kind, "backend": backend},
    ]}})
}

// ---------------------------------------------------------------- what is not a default

#[test]
fn an_empty_value_and_a_no_are_not_nothing() {
    let infra = json!({"nodeSelector": {"node-role.kubernetes.io/infra": ""}});
    let worker = json!({"nodeSelector": {"node-role.kubernetes.io/worker": ""}});
    let path = "Path nodeSelector[node-role.kubernetes.io/infra]";
    assert_eq!(pods(infra.clone(), json!({})), [format!("{path}:  | -")]);
    assert_eq!(pods(infra, worker).len(), 2);
    assert_eq!(
        pods(json!({"hostUsers": false}), json!({})),
        ["Path hostUsers: false | -"]
    );
    let claim = |spec: Value| {
        json!({"metadata": {"name": "db"}, "spec": {
            "template": {"spec": {}},
            "volumeClaimTemplates": [{"metadata": {"name": "data"}, "spec": spec}]}})
    };
    let kind = ComparedKind::StatefulSet;
    assert_eq!(
        lines_of(
            kind,
            claim(json!({"storageClassName": ""})),
            claim(json!({}))
        ),
        ["VolumePath data.storageClassName:  | -"]
    );
}

#[test]
fn a_key_somebody_typed_has_no_default() {
    let secret = |data: Value| external(json!({"target": {"template": {"data": data}}}));
    let kind = ComparedKind::ExternalSecret;
    let typed = secret(json!({"protocol": "TCP", "PASSWORD": "", "same": "x"}));
    assert_eq!(
        lines_of(kind, typed, secret(json!({"same": "x"}))),
        [
            "Path target.template.data.PASSWORD: present | -",
            "Path target.template.data.protocol: present | -",
        ]
    );
    // What the operator writes in a template is still one.
    let filled = json!({"engineVersion": "v2", "mergePolicy": "Replace", "data": {"a": "x"}});
    let filled = external(json!({"target": {"template": filled}}));
    assert_eq!(lines_of(kind, filled, secret(json!({"a": "x"}))), [""; 0]);
}

#[test]
fn the_default_of_a_pod_is_not_the_one_of_a_probe_or_of_a_container() {
    let probe = |grace: Value| {
        let mut probe = json!({"tcpSocket": {"port": 80}});
        if !grace.is_null() {
            probe["terminationGracePeriodSeconds"] = grace;
        }
        json!({"livenessProbe": probe})
    };
    assert_eq!(
        containers(probe(json!(30)), probe(Value::Null)),
        ["Path livenessProbe.terminationGracePeriodSeconds@api: 30 | -"]
    );
}

#[test]
fn an_entry_that_only_has_defaults_is_still_there() {
    let probe = |headers: Value| json!({"readinessProbe": {"httpGet": {"port": 80, "httpHeaders": headers}}});
    assert_eq!(
        containers(
            probe(json!([{"name": "X-Probe", "value": ""}])),
            probe(json!([]))
        ),
        ["Path readinessProbe.httpGet.httpHeaders[X-Probe]@api: X-Probe | -"]
    );
}

// ---------------------------------------------------------------- what is not thrown away

#[test]
fn a_container_says_the_list_it_is_in() {
    let proxy = || json!({"name": "proxy", "image": "envoy:1.30"});
    let sidecar = || json!({"name": "proxy", "image": "envoy:1.30", "restartPolicy": "Always"});
    let api = || json!({"name": "api", "image": "shop/api:1.8.2"});
    assert_eq!(
        pods(
            json!({"containers": [api(), proxy()]}),
            json!({"containers": [api()], "initContainers": [sidecar()]}),
        ),
        [
            "ContainerList@proxy: containers | initContainers",
            "Path restartPolicy@proxy: - | Always",
        ]
    );
    assert_eq!(
        pods(
            json!({"initContainers": [sidecar()]}),
            json!({"initContainers": [proxy()]}),
        ),
        ["Path restartPolicy@proxy: Always | -"]
    );
}

#[test]
fn the_order_of_the_init_containers_counts() {
    let inits = |names: &[&str]| {
        let own = |name: &&str| json!({"name": name, "image": "busybox:1"});
        json!({"initContainers": names.iter().map(own).collect::<Vec<_>>()})
    };
    assert_eq!(
        pods(inits(&["migrate", "seed"]), inits(&["seed", "migrate"])),
        ["Path initContainers: migrate, seed | seed, migrate"]
    );
    // One more is one container more: the others keep their order.
    assert_eq!(
        pods(
            inits(&["migrate", "seed"]),
            inits(&["migrate", "wait", "seed"])
        ),
        ["Container@wait: - | busybox:1"]
    );
    // The last source of the variables wins.
    let sources = |names: [&str; 2]| json!({"envFrom": names.map(|name| json!({"configMapRef": {"name": name}}))});
    assert_eq!(
        containers(sources(["base", "own"]), sources(["own", "base"])),
        ["Path envFrom@api: base, own | own, base"]
    );
}

#[test]
fn a_variable_says_all_of_its_source() {
    let env = |from: Value| json!({"env": [{"name": "LIMIT", "valueFrom": from}]});
    let field = |mut from: Value, divisor: &str| {
        from["divisor"] = json!(divisor);
        env(json!({"resourceFieldRef": from}))
    };
    let memory = || json!({"resource": "limits.memory"});
    assert_eq!(
        containers(field(memory(), "1Mi"), field(memory(), "0")),
        ["Path env[LIMIT].resourceFieldRef.divisor@api: 1Mi | 0"]
    );
    let key = |optional: bool| {
        env(json!({"secretKeyRef": {"name": "db", "key": "pass", "optional": optional}}))
    };
    assert_eq!(
        containers(key(true), key(false)),
        ["Path env[LIMIT].secretKeyRef.optional@api: true | false"]
    );
    let source =
        |optional: Value| json!({"envFrom": [{"secretRef": {"name": "db", "optional": optional}}]});
    assert_eq!(
        containers(source(json!(true)), source(Value::Null)),
        ["Path envFrom[Secret db].optional@api: true | -"]
    );
}

#[test]
fn a_claim_and_the_template_of_a_job_are_read_whole() {
    let claim = |limit: &str, team: &str| {
        json!({"metadata": {"name": "db"}, "spec": {
            "template": {"spec": {}},
            "volumeClaimTemplates": [{
                "apiVersion": "v1", "kind": "PersistentVolumeClaim", "status": {"phase": "Pending"},
                "metadata": {"name": "data", "creationTimestamp": null,
                             "labels": {"team": team, "app.kubernetes.io/instance": team}},
                "spec": {"resources": {"requests": {"storage": "1Gi"},
                                       "limits": {"storage": limit}}}}]}})
    };
    assert_eq!(
        lines_of(
            ComparedKind::StatefulSet,
            claim("1Gi", "a"),
            claim("2Gi", "b")
        ),
        [
            "VolumePath data.metadata.labels[team]: a | b",
            "VolumePath data.resources.limits.storage: 1Gi | 2Gi",
        ]
    );
    let job = |note: &str| {
        json!({"metadata": {"name": "report"}, "spec": {"schedule": "@daily", "jobTemplate": {
            "metadata": {"annotations": {"note": note}}, "spec": {"template": {"spec": {}}}}}})
    };
    assert_eq!(
        lines_of(ComparedKind::CronJob, job("a"), job("b")),
        ["Path jobTemplate.metadata.annotations[note]: hidden | hidden"]
    );
}

#[test]
fn a_selector_keeps_the_key_of_its_label() {
    let spread = |label: &str| {
        json!({"topologySpreadConstraints": [{"maxSkew": 1, "topologyKey": "zone",
            "labelSelector": {"matchLabels": {label: "api"}}}]})
    };
    assert_eq!(
        pods(spread("app"), spread("tier")),
        [
            "Path topologySpreadConstraints: labelSelector=(app=api) maxSkew=1 topologyKey=zone \
             | labelSelector=(tier=api) maxSkew=1 topologyKey=zone"
        ]
    );
}

#[test]
fn two_entries_of_one_name_are_two() {
    let ports = |protocols: &[&str]| {
        let own = |protocol: &&str| json!({"containerPort": 53, "protocol": protocol});
        json!({"ports": protocols.iter().map(own).collect::<Vec<_>>()})
    };
    assert_eq!(
        containers(ports(&["TCP", "UDP"]), ports(&["UDP"])),
        ["Port 53@api: 53 | -"]
    );
    assert_eq!(
        containers(ports(&["TCP", "UDP"]), ports(&["UDP", "TCP"])),
        [""; 0]
    );
    // `/` twice: for itself, and for all that is below it.
    let rules = |home: &str| {
        let mut rule = route("shop.test", "/", "Exact", home);
        let other = route("shop.test", "/", "Prefix", "app");
        let paths = rule["http"]["paths"].as_array_mut().expect("the paths");
        paths.push(other["http"]["paths"][0].clone());
        ingress(json!({"rules": [rule]}))
    };
    assert_eq!(
        lines_of(ComparedKind::Ingress, rules("home"), rules("landing")),
        ["Route / (Exact): Service:home/80 | Service:landing/80"]
    );
}

#[test]
fn what_an_external_secret_reads_whole_is_not_shown() {
    let from = |key: &str, text: &str, filled: bool| {
        let mut extract = json!({"key": key});
        if filled {
            // Another version of the operator writes its defaults.
            extract["conversionStrategy"] = json!("Default");
            extract["decodingStrategy"] = json!("None");
        }
        external(json!({"dataFrom": [
            {"extract": extract, "rewrite": [{"transform": {"template": text}}]},
            {"find": {"path": "app", "tags": {"team": text}, "name": {"regexp": text}}},
        ]}))
    };
    let kind = ComparedKind::ExternalSecret;
    assert_eq!(
        lines_of(
            kind,
            from("app/db", "s3cr3t-a", false),
            from("app/rw", "s3cr3t-b", true)
        ),
        [
            "RemoteKey dataFrom[0]: :app/db | :app/rw",
            "Path dataFrom[0].rewrite[0].transform.template: hidden | hidden",
            "Path dataFrom[1].find.name.regexp: hidden | hidden",
            "Path dataFrom[1].find.tags.team: hidden | hidden",
        ]
    );
    let same = || from("app/db", "s3cr3t", true);
    assert_eq!(
        lines_of(kind, from("app/db", "s3cr3t", false), same()),
        [""; 0]
    );
}

#[test]
fn a_file_is_not_the_text_of_its_code() {
    let config = |part: &str| json!({"metadata": {"name": "store"}, part: {"key.jks": "eA=="}});
    assert_eq!(
        lines_of(
            ComparedKind::ConfigMap,
            config("binaryData"),
            config("data")
        ),
        ["Key key.jks: hidden | hidden"]
    );
}

#[test]
fn a_default_is_shown_beside_another_value() {
    let pull = |tag: &str, policy: &str| json!({"image": format!("shop/api:{tag}"), "imagePullPolicy": policy});
    // Both sides have it: the tag says which one is a default, not which one is there.
    let image = "Image@api: shop/api:1.8.2 | shop/api:latest";
    assert_eq!(
        containers(pull("1.8.2", "Always"), pull("latest", "Always")),
        [image]
    );
    assert_eq!(
        containers(pull("1.8.2", "IfNotPresent"), pull("latest", "Always")),
        [image, "Path imagePullPolicy@api: IfNotPresent | Always"]
    );
    let root = |read_only: bool| json!({"securityContext": {"readOnlyRootFilesystem": read_only}});
    assert_eq!(
        containers(root(false), root(true)),
        ["Path securityContext.readOnlyRootFilesystem@api: false | true"]
    );
}

#[test]
fn what_a_tool_gives_to_each_side_is_no_difference() {
    let of = |release: &str| {
        deployment("api", |own| {
            let selector = json!({"app.kubernetes.io/instance": release, "app": "api"});
            own["metadata"]["labels"] = json!({
                "app.kubernetes.io/instance": release, "cattle.io/creator": release,
                "workload.user.cattle.io/workloadselector": release,
            });
            let term = json!({"topologyKey": "zone", "labelSelector": {
                "matchLabels": selector,
                "matchExpressions": [{"key": "app.kubernetes.io/instance", "operator": "In",
                                      "values": [release]}],
            }});
            own["spec"]["template"]["spec"]["affinity"] = json!({"podAntiAffinity": {
                "requiredDuringSchedulingIgnoredDuringExecution": [term]}});
        })
    };
    assert_eq!(
        lines_of(DEPLOYMENT, of("shop"), of("shop-staging")),
        [""; 0]
    );
}

#[test]
fn the_numbers_of_the_groups_are_the_whole_ones() {
    let config = |value: &str| {
        let keys = (0..COMPARE_MAX_LINES + 50).map(|at| (format!("k{at}"), json!(value)));
        let data: serde_json::Map<String, Value> = keys.collect();
        let labels = json!({"team": value});
        let object = json!({"metadata": {"name": "big", "labels": labels}, "data": data});
        (ComparedKind::ConfigMap, object)
    };
    let answer = compared(vec![config("a")], vec![config("b")]);
    assert_eq!(answer.differ[0].lines.len(), COMPARE_MAX_LINES);
    assert_eq!(answer.differ[0].more, 51);
    let total = |group| GroupTotal { group, total: 1 };
    assert_eq!(
        answer.groups,
        [CompareGroup::Configuration, CompareGroup::Other].map(total),
        "the label is beyond the lines that are listed"
    );
}

// ---------------------------------------------------------------- the network

#[test]
fn an_ingress_says_its_tls_even_without_a_secret() {
    let kind = ComparedKind::Ingress;
    let of = |tls: Value| {
        let rules = ["a.test", "b.test"].map(|host| route(host, "/", "Prefix", "web"));
        ingress(json!({"rules": rules, "tls": tls}))
    };
    let both = json!(["a.test", "b.test"]);
    let own = of(json!([{"hosts": both.clone()}]));
    assert_eq!(
        lines_of(kind, own.clone(), of(json!([]))),
        ["Certificates: no secret | -"]
    );
    let named = of(json!([{"hosts": both, "secretName": "tls"}]));
    assert_eq!(
        lines_of(kind, own, named.clone()),
        ["Certificates: no secret | Secret:tls"]
    );
    // One of the hosts is not covered.
    let part = of(json!([{"hosts": ["a.test"], "secretName": "tls"}]));
    assert_eq!(
        lines_of(kind, named, part),
        ["Certificates b.test: Secret:tls | -"]
    );
    let each = |a: &str, b: &str| {
        of(json!([{"hosts": ["a.test"], "secretName": a}, {"hosts": ["b.test"], "secretName": b}]))
    };
    assert_eq!(lines_of(kind, each("a", "b"), each("b", "a")).len(), 2);
}

#[test]
fn the_routes_of_two_ingresses_have_the_same_names() {
    let web = || route("shop.test", "/", "Prefix", "web");
    let admin = route("admin.test", "/admin", "Prefix", "admin");
    let left = ingress(json!({"rules": [web()]}));
    let right = ingress(json!({"rules": [web(), admin]}));
    assert_eq!(
        lines_of(ComparedKind::Ingress, left, right),
        [
            "Hosts: shop.test | admin.test, shop.test",
            "Route admin.test/admin: - | Service:admin/80",
            "NetworkPath admin.test/admin.pathType: - | Prefix",
        ]
    );
}

#[test]
fn a_service_keeps_the_labels_somebody_wrote_in_its_selector() {
    let kind = ComparedKind::Service;
    let service = |labels: Value, selector: Value| json!({"metadata": {"name": "api", "labels": labels}, "spec": {"selector": selector}});
    let track = |own: &str| service(json!({}), json!({"app": "api", "release": own}));
    assert_eq!(
        lines_of(kind, track("stable"), track("canary")),
        ["Selector: app=api, release=stable | app=api, release=canary"]
    );
    let version = |own: &str| service(json!({}), json!({"app.kubernetes.io/version": own}));
    assert_eq!(lines_of(kind, version("1.8.2"), version("1.9.0")).len(), 1);
    // What Helm and Rancher wrote is another value on each side, and says nothing.
    let helm = |release: &str| {
        let labels = json!({"heritage": "Helm", "release": release, "chart": release});
        let place = format!("apps.deployment-{release}-api");
        service(
            labels,
            json!({"app": "api", "release": release,
            "workload.user.cattle.io/workloadselector": place}),
        )
    };
    assert_eq!(lines_of(kind, helm("shop"), helm("shop-staging")), [""; 0]);
    let instance = |release: &str| {
        let label = json!({"app.kubernetes.io/instance": release});
        service(label.clone(), label)
    };
    assert_eq!(
        lines_of(kind, instance("shop"), instance("shop-staging")),
        [""; 0]
    );
    // One side only picks the Pods of its release.
    let bare = service(json!({}), json!({}));
    assert_eq!(lines_of(kind, instance("shop"), bare).len(), 1);
}

// ---------------------------------------------------------------- the releases

#[test]
fn a_release_whose_chart_is_not_known_is_not_the_same() {
    let marks = Marks::default();
    let of = |chart: Option<&str>| {
        let own = deployment("api", |own| {
            own["metadata"]["annotations"] = json!({"meta.helm.sh/release-name": "shop"});
            if let Some(chart) = chart {
                own["metadata"]["labels"] = json!({"helm.sh/chart": chart});
            }
        });
        let mut side = side(vec![(DEPLOYMENT, own)], &marks);
        let release = Reduced {
            name: "shop".to_string(),
            ..Reduced::default()
        };
        side.kinds.insert(ComparedKind::Release, Ok(vec![release]));
        side
    };
    let told = |left: Option<&str>, right: Option<&str>| {
        compare(
            (place("shop"), of(left)),
            (place("shop-staging"), of(right)),
        )
    };
    let answer = told(None, None);
    assert_eq!(
        (answer.unknown, answer.unknown_total),
        (vec!["shop".to_string()], 1)
    );
    assert_eq!(answer.same.len(), 1, "the Deployment");
    assert_eq!(told(Some("shop-1.0.0"), None).unknown_total, 1);
    let answer = told(Some("shop-1.0.0"), Some("shop-1.0.0"));
    assert_eq!((answer.unknown_total, answer.same_total()), (0, 2));
    assert_eq!(told(Some("shop-1.0.0"), Some("shop-3.0.0")).differ_total, 1);
}

#[test]
fn a_chart_comes_from_the_kinds_both_sides_read() {
    let marks = Marks::default();
    let of = |refused: bool| {
        let owned = |name: &str, chart: &str| {
            deployment(name, |own| {
                own["metadata"]["annotations"] = json!({"meta.helm.sh/release-name": "shop"});
                own["metadata"]["labels"] = json!({"helm.sh/chart": chart});
            })
        };
        let redis = owned("redis", "redis-19.1.0");
        let objects = vec![
            (DEPLOYMENT, owned("api", "shop-1.0.0")),
            (ComparedKind::StatefulSet, redis),
        ];
        let mut side = side(objects, &marks);
        let release = Reduced {
            name: "shop".to_string(),
            ..Reduced::default()
        };
        side.kinds.insert(ComparedKind::Release, Ok(vec![release]));
        if refused {
            let no = Err(GapWhy::Forbidden);
            side.kinds.insert(ComparedKind::StatefulSet, no);
        }
        side
    };
    let answer = compare(
        (place("shop"), of(false)),
        (place("shop-staging"), of(true)),
    );
    assert!(answer.differ.is_empty(), "{:?}", answer.differ);
    assert_eq!((answer.same_total(), answer.gaps.len()), (2, 1));
}

#[test]
fn a_release_that_only_names_the_chart_it_depends_on_is_not_the_same() {
    let marks = Marks::default();
    let of = |own_chart: Option<&str>| {
        let owned = |name: &str, chart: Option<&str>| {
            deployment(name, |own| {
                own["metadata"]["annotations"] = json!({"meta.helm.sh/release-name": "shop"});
                if let Some(chart) = chart {
                    own["metadata"]["labels"] = json!({"helm.sh/chart": chart});
                }
            })
        };
        let objects = vec![
            (DEPLOYMENT, owned("api", own_chart)),
            (DEPLOYMENT, owned("redis", Some("redis-19.1.0"))),
        ];
        let mut side = side(objects, &marks);
        let release = Reduced {
            name: "shop".to_string(),
            ..Reduced::default()
        };
        side.kinds.insert(ComparedKind::Release, Ok(vec![release]));
        side
    };
    let told = |left: Option<&str>, right: Option<&str>| {
        compare(
            (place("shop"), of(left)),
            (place("shop-staging"), of(right)),
        )
    };
    let answer = told(None, None);
    assert_eq!(answer.unknown, ["shop"]);
    assert_eq!(answer.same_total(), 2, "the two Deployments");
    let both = told(Some("shop-1.0.0"), Some("shop-1.0.0"));
    assert_eq!((both.unknown_total, both.same_total()), (0, 3));
}

// ---------------------------------------------------------------- judged with both sides

const INSTANCE: &str = "app.kubernetes.io/instance";

/// A Service of the release `label`, which picks the Pods of the release `picks`.
fn picking(label: &str, picks: &str) -> Value {
    json!({"metadata": {"name": "api", "labels": {INSTANCE: label}},
           "spec": {"selector": {"app": "api", INSTANCE: picks}}})
}

#[test]
fn the_label_of_a_release_is_judged_with_both_sides() {
    // Argo CD writes the name of its Application over the label of the object, not over the
    // selector.
    let kind = ComparedKind::Service;
    assert_eq!(
        lines_of(
            kind,
            picking("shop", "shop"),
            picking("shop-staging", "shop")
        ),
        [""; 0]
    );
    let spread = |label: &str| {
        deployment("api", |own| {
            own["metadata"]["labels"] = json!({INSTANCE: label});
            own["spec"]["template"]["spec"]["topologySpreadConstraints"] = json!([{
                "maxSkew": 1, "topologyKey": "zone",
                "labelSelector": {"matchLabels": {INSTANCE: "shop"}}}]);
        })
    };
    assert_eq!(
        lines_of(DEPLOYMENT, spread("shop"), spread("shop-staging")),
        [""; 0]
    );
    // Its Application has another name than the release: the Pods have the one of the release.
    let side = |application: &str, release: &str| {
        let own = deployment("api", |own| {
            own["metadata"]["labels"] = json!({INSTANCE: application});
            own["spec"]["template"]["metadata"] = json!({"labels": {INSTANCE: release}});
        });
        vec![(DEPLOYMENT, own), (kind, picking(application, release))]
    };
    let answer = compared(side("prod-api", "api-prod"), side("stg-api", "api-stg"));
    assert!(answer.differ.is_empty(), "{:?}", answer.differ);
    // The Pods of a release no pair is of.
    assert_eq!(
        lines_of(kind, picking("shop", "old"), picking("shop", "new")),
        [format!(
            "Selector: app=api, {INSTANCE}=old | app=api, {INSTANCE}=new"
        )]
    );
}

#[test]
fn a_label_of_helm_on_one_side_is_not_absent_there() {
    let of = |installed: bool| {
        deployment("api", |own| {
            let labels = json!({"app": "api", "chart": "api-1.2.0", "release": "shop"});
            own["metadata"]["labels"] = labels.clone();
            own["spec"]["template"]["metadata"] = json!({"labels": labels});
            if installed {
                own["metadata"]["annotations"] = json!({"meta.helm.sh/release-name": "shop"});
            }
        })
    };
    assert_eq!(lines_of(DEPLOYMENT, of(true), of(false)), [""; 0]);
    assert_eq!(lines_of(DEPLOYMENT, of(false), of(true)), [""; 0]);
}

#[test]
fn what_an_object_calls_itself_is_shown_beside_another_name() {
    let kind = ComparedKind::ExternalSecret;
    let of = |name: &str, target: &str| {
        let labels = json!({"app.kubernetes.io/name": "db"});
        json!({"metadata": {"name": name, "labels": labels},
               "spec": {"target": {"name": target}}})
    };
    assert_eq!(
        lines_of(kind, of("db", "db"), of("db", "db-credentials")),
        ["Path target.name: db | db-credentials"]
    );
    // One Secret, whatever makes it.
    assert_eq!(lines_of(kind, of("shop-db", "db"), of("db", "db")), [""; 0]);
    // Each has its own name.
    assert_eq!(
        lines_of(kind, of("db", "db"), of("db-staging", "db-staging")),
        [""; 0]
    );
    // The namespace of the object, in the metadata of its Pods.
    let pods = |own: &str, written: &str| {
        deployment("api", |object| {
            object["metadata"]["namespace"] = json!(own);
            object["spec"]["template"]["metadata"] = json!({"namespace": written});
        })
    };
    assert_eq!(
        lines_of(
            DEPLOYMENT,
            pods("shop", "shop"),
            pods("shop-staging", "shop-staging")
        ),
        [""; 0]
    );
    assert_eq!(
        lines_of(
            DEPLOYMENT,
            pods("shop", "shop"),
            pods("shop-staging", "shop")
        ),
        [""; 0],
        "the same text"
    );
    assert_eq!(
        lines_of(
            DEPLOYMENT,
            pods("shop", "shop"),
            pods("shop-staging", "other")
        ),
        ["Path template.metadata.namespace: shop | other"]
    );
}

#[test]
fn a_source_that_must_be_there_is_shown_beside_one_that_may_not() {
    let of =
        |optional: bool| json!({"envFrom": [{"secretRef": {"name": "db", "optional": optional}}]});
    assert_eq!(
        containers(of(false), of(true)),
        ["Path envFrom[Secret db].optional@api: false | true"]
    );
    let bare = json!({"envFrom": [{"secretRef": {"name": "db"}}]});
    assert_eq!(containers(of(false), bare), [""; 0]);
}

#[test]
fn the_labels_of_the_tools_are_left_out_of_the_secret_that_is_made() {
    let of = |release: &str, team: &str| {
        external(json!({"target": {"template": {"metadata": {
            "labels": {"helm.sh/chart": release, INSTANCE: release, "team": team},
            "annotations": {"argocd.argoproj.io/tracking-id": release},
        }}}}))
    };
    let kind = ComparedKind::ExternalSecret;
    assert_eq!(
        lines_of(kind, of("shop", "a"), of("shop-staging", "a")),
        [""; 0]
    );
    assert_eq!(
        lines_of(kind, of("shop", "a"), of("shop-staging", "b")),
        ["Path target.template.metadata.labels.team: hidden | hidden"]
    );
}

#[test]
fn a_workload_says_which_pods_it_counts() {
    let of = |labels: Value| {
        deployment("api", |own| {
            own["spec"]["selector"] = json!({"matchLabels": labels});
            own["spec"]["template"]["metadata"] = json!({"labels": {"app": "api", "tier": "web"}});
        })
    };
    let one = of(json!({"app": "api"}));
    assert_eq!(
        lines_of(DEPLOYMENT, one, of(json!({"app": "api", "tier": "web"}))),
        ["Path selector: app=api | app=api tier=web"]
    );
}

#[test]
fn a_queue_of_a_job_is_not_one_run() {
    let of = |spec: Value| json!({"metadata": {"name": "sync"}, "spec": {"jobTemplate": {"spec": spec}}});
    let lines = |left: Value, right: Value| lines_of(ComparedKind::CronJob, of(left), of(right));
    let queue = || json!({"parallelism": 5});
    let one = || json!({"parallelism": 5, "completions": 1});
    assert_eq!(
        lines(queue(), one()),
        ["Path jobTemplate.spec.completions: - | 1"]
    );
    assert_eq!(lines(json!({}), json!({"completions": 1})), [""; 0]);
    assert_eq!(
        lines(json!({}), json!({"parallelism": 1, "completions": 1})),
        [""; 0]
    );
    assert_eq!(
        lines(one(), json!({})),
        ["Path jobTemplate.spec.parallelism: 5 | -"]
    );
}
