//! The pairing, each kind of difference, what is left out, and what is refused.

use kd_api::compare::{CompareGroup, SetAside};
use serde_json::{Value, json};

use super::rules::{chart_of, is_default};
use super::*;
use crate::live::TransportError;
use crate::live::fake::{FakeApiServer, FakeResponse, RouteMatch};

mod pairs;
mod same;

type Objects = Vec<(ComparedKind, Value)>;

fn place(namespace: &str) -> Place {
    Place {
        context: "eks-paris".to_string(),
        namespace: namespace.to_string(),
        user: Some("jean".to_string()),
    }
}

fn side(objects: Objects, marks: &Marks) -> SideRead {
    let mut side = SideRead {
        exists: true,
        answered: true,
        ..SideRead::default()
    };
    for (kind, object) in objects {
        let read = side.kinds.entry(kind).or_insert_with(|| Ok(Vec::new()));
        if let Ok(read) = read {
            read.extend(reduce::reduce(kind, object, marks));
        }
    }
    side
}

fn compared(left: Objects, right: Objects) -> Comparison {
    let marks = Marks::default();
    compare(
        (place("shop"), side(left, &marks)),
        (place("shop-staging"), side(right, &marks)),
    )
}

/// The lines of the only object that differs, as `field name@container: left | right`.
fn lines_of(kind: ComparedKind, left: Value, right: Value) -> Vec<String> {
    let answer = compared(vec![(kind, left)], vec![(kind, right)]);
    assert!(answer.lone.is_empty(), "{:?}", answer.lone);
    let object = answer.differ.into_iter().next();
    object.map_or_else(Vec::new, |own| own.lines.iter().map(line).collect())
}

fn line(line: &ComparedLine) -> String {
    let value = |own: &ComparedValue| match own {
        ComparedValue::Absent => "-".to_string(),
        ComparedValue::Present => "present".to_string(),
        ComparedValue::Hidden => "hidden".to_string(),
        ComparedValue::Text(text) => text.clone(),
        ComparedValue::Range { min, max } => format!("{min}..{max}"),
        ComparedValue::Reference { kind, name, key } => {
            let key = key.as_ref().map(|key| format!("/{key}"));
            format!("{kind}:{name}{}", key.unwrap_or_default())
        }
        ComparedValue::NoSecret => "no secret".to_string(),
    };
    let name = line.name.as_ref().map(|own| format!(" {own}"));
    let container = line.container.as_ref().map(|own| format!("@{own}"));
    format!(
        "{:?}{}{}: {} | {}",
        line.field,
        name.unwrap_or_default(),
        container.unwrap_or_default(),
        value(&line.left),
        value(&line.right),
    )
}

/// A Deployment with one container, changed by `change`.
fn deployment(name: &str, change: impl FnOnce(&mut Value)) -> Value {
    let mut object = json!({
        "metadata": {"name": name},
        "spec": {
            "replicas": 1,
            "template": {"spec": {"containers": [{"name": "api", "image": "shop/api:1.8.2"}]}},
        },
    });
    change(&mut object);
    object
}

fn container(change: impl FnOnce(&mut Value)) -> Value {
    deployment("api", |own| {
        change(&mut own["spec"]["template"]["spec"]["containers"][0]);
    })
}

const DEPLOYMENT: ComparedKind = ComparedKind::Deployment;

// ---------------------------------------------------------------- the pairing

#[test]
fn objects_pair_by_name_then_by_the_name_of_their_application() {
    let app = |name: &str, app: &str| {
        deployment(name, |own| {
            own["metadata"]["labels"] = json!({"app.kubernetes.io/name": app});
        })
    };
    let answer = compared(
        vec![
            (DEPLOYMENT, app("api", "api")),
            (DEPLOYMENT, app("search", "search")),
            (DEPLOYMENT, app("a", "twins")),
            (DEPLOYMENT, app("b", "twins")),
        ],
        vec![
            (DEPLOYMENT, app("api", "other")),
            (DEPLOYMENT, app("search-staging", "search")),
            (DEPLOYMENT, app("c", "twins")),
        ],
    );
    let differ: Vec<_> = answer
        .differ
        .iter()
        .map(|own| (own.left.name.as_str(), own.right.name.as_str()))
        .collect();
    assert_eq!(differ, [("api", "api")], "the name comes before the label");
    // Another name is not a difference.
    assert_eq!(answer.same[0].names, ["search"]);
    let lone: Vec<_> = answer
        .lone
        .iter()
        .map(|own| (own.key.name.as_str(), own.side))
        .collect();
    let twins = [("a", Side::Left), ("b", Side::Left), ("c", Side::Right)];
    assert_eq!(lone, twins, "two of them: nobody can tell which");
    assert_eq!(answer.lone[0].key.namespace.as_deref(), Some("shop"));
    assert_eq!(
        answer.lone[2].key.namespace.as_deref(),
        Some("shop-staging")
    );
}

#[test]
fn the_hash_of_kustomize_is_not_a_name() {
    let config = |name: &str, at: &str| {
        let object = json!({
            "metadata": {"name": name, "creationTimestamp": at},
            "data": {"level": at},
        });
        (ComparedKind::ConfigMap, object)
    };
    let user = |name: &str| {
        let object = container(|own| own["envFrom"] = json!([{"configMapRef": {"name": name}}]));
        (DEPLOYMENT, object)
    };
    let answer = compared(
        vec![
            config("api-config-7g2k9d8h5t", "2026-12-01T00:00:00Z"),
            config("api-config-bf4h6m8k2t", "2026-12-02T00:00:00Z"),
            user("api-config-bf4h6m8k2t"),
        ],
        vec![
            config("api-config-ccd4hh79t5", "2026-12-02T00:00:00Z"),
            user("api-config-ccd4hh79t5"),
        ],
    );
    // The ConfigMap of the hash before is not compared, and the name of the new one is no
    // difference of the Deployment.
    assert!(answer.differ.is_empty(), "{:?}", answer.differ);
    assert!(answer.lone.is_empty(), "{:?}", answer.lone);
    assert_eq!(answer.same_total(), 2);
}

#[test]
fn a_reference_follows_its_pair() {
    let config = |name: &str| {
        let labels = json!({"app.kubernetes.io/name": "api"});
        let object = json!({"metadata": {"name": name, "labels": labels}});
        (ComparedKind::ConfigMap, object)
    };
    let mounts = |name: &str| {
        deployment("api", |own| {
            own["spec"]["template"]["spec"]["volumes"] =
                json!([{"name": "config", "configMap": {"name": name, "defaultMode": 420}}]);
        })
    };
    let answer = compared(
        vec![config("api"), (DEPLOYMENT, mounts("api"))],
        vec![config("api-staging"), (DEPLOYMENT, mounts("api-staging"))],
    );
    assert!(answer.differ.is_empty(), "{:?}", answer.differ);
    // One that was not paired is another object.
    let lines = lines_of(DEPLOYMENT, mounts("api"), mounts("legacy"));
    assert_eq!(lines, ["Volume config: ConfigMap:api | ConfigMap:legacy"]);
}

// ---------------------------------------------------------------- the differences

#[test]
fn a_container_says_its_image_and_what_it_asks_for() {
    let left = container(|own| {
        own["resources"] = json!({
            "requests": {"cpu": "1000m", "memory": "512Mi"},
            "limits": {"memory": "1Gi", "nvidia.com/gpu": "1"},
        });
    });
    let right = container(|own| {
        own["image"] = json!("shop/api:1.9.0");
        own["resources"] = json!({
            "requests": {"cpu": 1, "memory": "256Mi"},
            "limits": {"memory": "1024Mi"},
        });
    });
    assert_eq!(
        lines_of(DEPLOYMENT, left, right),
        [
            "Image@api: shop/api:1.8.2 | shop/api:1.9.0",
            "MemoryRequest@api: 512Mi | 256Mi",
            "Resource resources.limits.nvidia.com/gpu@api: 1 | -",
        ]
    );
}

#[test]
fn a_value_somebody_typed_is_never_given() {
    let left = container(|own| {
        own["env"] = json!([
            {"name": "LEVEL", "value": "s3cr3t-left"},
            {"name": "SAME", "value": "s3cr3t-same"},
            {"name": "PASSWORD", "valueFrom": {"secretKeyRef": {"name": "db", "key": "pass"}}},
        ]);
        own["args"] = json!(["--token=s3cr3t-left"]);
        own["command"] = json!(["/run"]);
        own["readinessProbe"] = json!({"httpGet": {
            "path": "/ready?token=s3cr3t-left", "port": 80,
            "httpHeaders": [{"name": "Authorization", "value": "s3cr3t-left"}],
        }});
    });
    let right = container(|own| {
        own["env"] = json!([
            {"name": "SAME", "value": "s3cr3t-same"},
            {"name": "LEVEL", "value": "s3cr3t-right"},
            {"name": "PASSWORD", "valueFrom": {"secretKeyRef": {"name": "db-rw", "key": "pass"}}},
            {"name": "NEW", "value": "s3cr3t-right"},
        ]);
        own["args"] = json!(["--token=s3cr3t-right"]);
        own["readinessProbe"] = json!({"httpGet": {
            "path": "/ready?token=s3cr3t-right", "port": 80,
            "httpHeaders": [{"name": "Authorization", "value": "s3cr3t-right"}],
        }});
    });
    let config = |value: &str| {
        let object = json!({
            "metadata": {"name": "api", "annotations": {"note": value}},
            "data": {"url": value, "same": "s3cr3t"},
        });
        (ComparedKind::ConfigMap, object)
    };
    let answer = compared(
        vec![(DEPLOYMENT, left), config("s3cr3t-left")],
        vec![(DEPLOYMENT, right), config("s3cr3t-right")],
    );
    let lines: Vec<String> = answer.differ[0].lines.iter().map(line).collect();
    assert_eq!(
        lines,
        [
            "Variable LEVEL@api: hidden | hidden",
            "Variable NEW@api: - | present",
            "Variable PASSWORD@api: Secret:db/pass | Secret:db-rw/pass",
            "Command@api: present | -",
            "Arguments@api: hidden | hidden",
            "Path readinessProbe.httpGet.httpHeaders[Authorization].value@api: hidden | hidden",
            "Path readinessProbe.httpGet.path@api: hidden | hidden",
        ]
    );
    let lines: Vec<String> = answer.differ[1].lines.iter().map(line).collect();
    let config = [
        "Key url: hidden | hidden",
        "Annotation note: hidden | hidden",
    ];
    assert_eq!(lines, config);
    let sent = serde_json::to_string(&answer).expect("an answer is JSON");
    assert!(!sent.contains("s3cr3t"), "{sent}");
}

#[test]
fn a_container_of_one_side_is_one_line() {
    let right = deployment("api", |own| {
        own["spec"]["template"]["spec"]["containers"] = json!([
            {"name": "api", "image": "shop/api:1.8.2"},
            {"name": "proxy", "image": "envoy:1.30", "args": ["-x"], "ports": [{"containerPort": 1}]},
        ]);
    });
    let lines = lines_of(DEPLOYMENT, deployment("api", |_| {}), right);
    assert_eq!(lines, ["Container@proxy: - | envoy:1.30"]);
}

#[test]
fn the_volumes_the_ports_and_the_rest_of_a_workload() {
    let database = |size: &str, class: &str, grace: u32| {
        json!({
            "metadata": {"name": "postgres"},
            "spec": {
                "template": {"spec": {
                    "terminationGracePeriodSeconds": grace,
                    "tolerations": [{"key": class, "operator": "Exists"}],
                    "containers": [{"name": "db", "image": "postgres:17",
                        "ports": [{"name": "sql", "containerPort": 5432, "protocol": "TCP"}],
                        "volumeMounts": [{"name": "data", "mountPath": "/data", "subPath": class}]}],
                }},
                "volumeClaimTemplates": [{
                    "metadata": {"name": "data"},
                    "spec": {"storageClassName": class, "volumeMode": "Filesystem",
                             "resources": {"requests": {"storage": size}}},
                }],
            },
        })
    };
    let kind = ComparedKind::StatefulSet;
    let lines = lines_of(
        kind,
        database("100Gi", "gp3", 30),
        database("10Gi", "io2", 60),
    );
    assert_eq!(
        lines,
        [
            "VolumeSize data: 100Gi | 10Gi",
            "Mount /data@db: data · gp3 | data · io2",
            "VolumePath data.storageClassName: gp3 | io2",
            "Path terminationGracePeriodSeconds: 30 | 60",
            "Path tolerations: key=gp3 operator=Exists | key=io2 operator=Exists",
        ]
    );
}

#[test]
fn a_service_and_an_ingress_say_where_they_send() {
    let service = |target: u32, address: &str| {
        json!({
            "metadata": {"name": "api"},
            "spec": {
                "type": "NodePort", "clusterIP": address, "clusterIPs": [address],
                "ipFamilies": ["IPv4"], "ipFamilyPolicy": "SingleStack", "sessionAffinity": "None",
                "selector": {"app": "api"},
                "ports": [{"name": "http", "port": 80, "targetPort": target, "nodePort": target,
                           "protocol": "TCP"}],
            },
        })
    };
    let lines = lines_of(
        ComparedKind::Service,
        service(8080, "10.0.0.1"),
        service(8081, "None"),
    );
    let expected = [
        "Port http: 80 → 8080 | 80 → 8081",
        "NetworkPath clusterIP: - | None",
    ];
    assert_eq!(
        lines, expected,
        "the addresses and the node ports are given"
    );

    let ingress = |host: &str, port: u32, class: Value| {
        let backend = json!({"service": {"name": "api", "port": {"number": port}}});
        json!({
            "metadata": {"name": "storefront"},
            "spec": {
                "ingressClassName": class,
                "tls": [{"hosts": [host], "secretName": "tls"}],
                "rules": [{"host": host, "http": {"paths": [
                    {"path": "/", "pathType": "Prefix", "backend": backend},
                ]}}],
            },
        })
    };
    let lines = lines_of(
        ComparedKind::Ingress,
        ingress("shop.example.com", 80, json!("nginx")),
        ingress("staging.example.com", 81, Value::Null),
    );
    assert_eq!(
        lines,
        [
            "Hosts: shop.example.com | staging.example.com",
            "Route /: Service:api/80 | Service:api/81",
            "IngressClass: nginx | -",
        ]
    );
}

#[test]
fn an_external_secret_says_its_store_and_what_it_reads() {
    let external = |store: &str, key: &str, target: Value| {
        json!({
            "metadata": {"name": "shop-db"},
            "spec": {
                "refreshInterval": "1h",
                "secretStoreRef": {"kind": "ClusterSecretStore", "name": store},
                "target": target,
                "data": [{"secretKey": "password", "remoteRef": {
                    "key": key, "property": "pass", "conversionStrategy": "Default"}}],
            },
        })
    };
    let template = json!({"creationPolicy": "Owner", "name": "shop-db",
                          "template": {"data": {"path": "s3cr3t"}}});
    let lines = lines_of(
        ComparedKind::ExternalSecret,
        external("aws-main", "prod/db", json!({})),
        external("aws-sandbox", "staging/db", template),
    );
    assert_eq!(
        lines,
        [
            "Store: ClusterSecretStore:aws-main | ClusterSecretStore:aws-sandbox",
            "RemoteKey password: :prod/db/pass | :staging/db/pass",
            "Path target.template.data.path: - | present",
        ]
    );
}

#[test]
fn a_cron_job_says_when_it_runs() {
    let job = |schedule: &str, suspend: bool, limit: u32| {
        json!({
            "metadata": {"name": "report"},
            "spec": {
                "schedule": schedule, "suspend": suspend, "concurrencyPolicy": "Allow",
                "jobTemplate": {"spec": {"backoffLimit": limit, "template": {"spec": {
                    "restartPolicy": "OnFailure",
                    "containers": [{"name": "run", "image": "shop/report:1"}]}}}},
            },
        })
    };
    let lines = lines_of(
        ComparedKind::CronJob,
        job("0 2 * * *", false, 6),
        job("0 4 * * *", true, 2),
    );
    assert_eq!(
        lines,
        [
            "Schedule: 0 2 * * * | 0 4 * * *",
            "Path jobTemplate.spec.backoffLimit: 6 | 2",
            "Path suspend: false | true",
        ]
    );
}

#[test]
fn every_field_is_in_a_group_the_page_can_hide() {
    let answer = compared(
        vec![(
            DEPLOYMENT,
            deployment("api", |own| own["spec"]["replicas"] = json!(3)),
        )],
        vec![(DEPLOYMENT, deployment("api", |_| {}))],
    );
    let groups: Vec<CompareGroup> = answer.differ[0]
        .lines
        .iter()
        .map(|own| own.field.group())
        .collect();
    assert_eq!(groups, [CompareGroup::Replicas]);
    assert_eq!(answer.differ[0].same, 1, "the image");
}

// ---------------------------------------------------------------- the noise

#[test]
fn what_the_server_and_the_tools_write_is_no_difference() {
    // Nobody writes a selector but the user: the server asks for one.
    let bare = deployment("api", |own| {
        own["spec"]["selector"] = json!({"matchLabels": {"app": "api"}});
    });
    let filled = deployment("api", |own| {
        own["metadata"] = json!({
            "name": "api", "namespace": "shop-staging", "uid": "u", "resourceVersion": "9",
            "generation": 4, "creationTimestamp": "2026-12-01T00:00:00Z",
            "managedFields": [{"manager": "helm"}],
            "labels": {
                "helm.sh/chart": "api-1.0.0", "app.kubernetes.io/instance": "shop-staging",
                "app.kubernetes.io/managed-by": "Helm", "argocd.argoproj.io/instance": "shop",
            },
            "annotations": {
                "kubectl.kubernetes.io/last-applied-configuration": "{}",
                "deployment.kubernetes.io/revision": "7", "meta.helm.sh/release-name": "shop",
                "argocd.argoproj.io/tracking-id": "x",
            },
        });
        let spec = &mut own["spec"];
        spec["revisionHistoryLimit"] = json!(10);
        spec["progressDeadlineSeconds"] = json!(600);
        spec["selector"] = json!({"matchLabels": {"app": "api"}});
        spec["strategy"] = json!({"type": "RollingUpdate",
            "rollingUpdate": {"maxSurge": "25%", "maxUnavailable": "25%"}});
        spec["template"]["metadata"] = json!({"creationTimestamp": null, "annotations": {
            "kubectl.kubernetes.io/restartedAt": "2026-12-01", "checksum/config": "abc"}});
        let pod = &mut spec["template"]["spec"];
        pod["dnsPolicy"] = json!("ClusterFirst");
        pod["restartPolicy"] = json!("Always");
        pod["schedulerName"] = json!("default-scheduler");
        pod["securityContext"] = json!({});
        pod["terminationGracePeriodSeconds"] = json!(30);
        pod["serviceAccount"] = json!("default");
        pod["serviceAccountName"] = json!("default");
        pod["containers"][0]["imagePullPolicy"] = json!("IfNotPresent");
        pod["containers"][0]["terminationMessagePath"] = json!("/dev/termination-log");
        pod["containers"][0]["terminationMessagePolicy"] = json!("File");
        pod["containers"][0]["resources"] = json!({});
        own["status"] = json!({"replicas": 1, "observedGeneration": 4});
    });
    let answer = compared(vec![(DEPLOYMENT, bare)], vec![(DEPLOYMENT, filled)]);
    assert!(answer.differ.is_empty(), "{:?}", answer.differ);
    assert_eq!(answer.same_total(), 1);
}

#[test]
fn what_is_not_a_default_is_kept() {
    assert!(is_default(false, "strategy.type", &json!("RollingUpdate")));
    assert!(!is_default(false, "strategy.type", &json!("Recreate")));
    assert!(
        !is_default(true, "myprotocol", &json!("TCP")),
        "the end of a word"
    );
    assert!(is_default(false, "restartPolicy", &json!("Always")));
    assert!(!is_default(true, "restartPolicy", &json!("Always")));
    // The tag moves: the server would have written `Always`.
    let left = container(|own| own["image"] = json!("shop/api:latest"));
    let right = container(|own| {
        own["image"] = json!("shop/api:latest");
        own["imagePullPolicy"] = json!("IfNotPresent");
        own["securityContext"] = json!({"runAsNonRoot": false, "privileged": false});
    });
    assert_eq!(
        lines_of(DEPLOYMENT, left, right),
        [
            "Path imagePullPolicy@api: - | IfNotPresent",
            "Path securityContext.runAsNonRoot@api: - | false",
        ]
    );
}

#[test]
fn a_label_of_the_pods_is_not_said_twice() {
    let labelled = |team: &str, tier: &str| {
        deployment("api", |own| {
            own["metadata"]["labels"] = json!({"team": team});
            own["spec"]["template"]["metadata"]["labels"] = json!({"team": team, "tier": tier});
        })
    };
    assert_eq!(
        lines_of(DEPLOYMENT, labelled("a", "web"), labelled("b", "job")),
        ["Label team: a | b", "PodLabel tier: web | job"]
    );
}

#[test]
fn what_the_cluster_puts_in_each_namespace_is_left_out() {
    let config = |name: &str| {
        let object = json!({"metadata": {"name": name}, "data": {"a": "b"}});
        (ComparedKind::ConfigMap, object)
    };
    let solver = json!({"metadata": {"name": "cm-acme-http-solver-x",
        "labels": {"acme.cert-manager.io/http01-solver": "true"}}, "spec": {}});
    let left = vec![
        config("kube-root-ca.crt"),
        config("istio-ca-root-cert"),
        (ComparedKind::Service, solver),
    ];
    assert_eq!(compared(left, Vec::new()), Comparison::default());
}

#[test]
fn the_label_of_a_chart_gives_its_name_and_its_version() {
    for (label, chart) in [
        ("redis-19.1.0", Some(("redis", "19.1.0"))),
        (
            "kube-prometheus-stack-61.3.2",
            Some(("kube-prometheus-stack", "61.3.2")),
        ),
        ("k8s-2048-v1.0.0-rc.1", Some(("k8s-2048", "v1.0.0-rc.1"))),
        ("redis", None),
    ] {
        assert_eq!(chart_of(label), chart, "{label}");
    }
}

// ---------------------------------------------------------------- the reading

fn list(server: &FakeApiServer, path: &str, items: &[Value]) {
    let body = json!({"kind": "List", "metadata": {}, "items": items});
    let answer = FakeResponse::json(200, &body.to_string());
    server.always(RouteMatch::get(path), answer);
}

/// The Secrets of `namespace` as a Table, and the releases Helm keeps there.
fn secrets(
    server: &FakeApiServer,
    namespace: &str,
    rows: &[(&str, &str, &str)],
    releases: &[&str],
) {
    let path = format!("/api/v1/namespaces/{namespace}/secrets");
    let rows: Vec<Value> = rows
        .iter()
        .map(|(name, kind, age)| json!({"cells": [name, kind, 2, age], "object": null}))
        .collect();
    let table = json!({
        "kind": "Table", "metadata": {}, "rows": rows,
        "columnDefinitions": [{"name": "Name"}, {"name": "Type"}, {"name": "Data"}, {"name": "Age"}],
    });
    let heads: Vec<Value> = releases
        .iter()
        .map(|name| json!({"metadata": {"name": name, "labels": {"owner": "helm", "name": name}}}))
        .collect();
    let heads = json!({"kind": "PartialObjectMetadataList", "metadata": {}, "items": heads});
    server.always(
        RouteMatch::get(&path).query("includeObject", "None"),
        FakeResponse::json(200, &table.to_string()),
    );
    server.always(
        RouteMatch::get(&path),
        FakeResponse::json(200, &heads.to_string()),
    );
}

/// A cluster with one release of one Deployment. The first route that matches answers: `first`
/// puts the ones a test wants otherwise, with a query of their own (the same route twice is
/// one).
fn cluster(namespace: &str, version: &str, first: impl FnOnce(&FakeApiServer)) -> FakeApiServer {
    let server = FakeApiServer::new();
    first(&server);
    let of = |group: &str, plural: &str| format!("/apis/{group}/namespaces/{namespace}/{plural}");
    let place = format!("/api/v1/namespaces/{namespace}");
    server.always(RouteMatch::get(&place), FakeResponse::json(200, "{}"));
    let api = deployment("api", |own| {
        own["metadata"]["labels"] = json!({"helm.sh/chart": format!("shop-{version}")});
        own["metadata"]["annotations"] = json!({"meta.helm.sh/release-name": "shop"});
    });
    list(&server, &of("apps/v1", "deployments"), &[api]);
    for (group, plural) in [
        ("apps/v1", "statefulsets"),
        ("apps/v1", "daemonsets"),
        ("batch/v1", "cronjobs"),
        ("networking.k8s.io/v1", "ingresses"),
        ("autoscaling/v2", "horizontalpodautoscalers"),
    ] {
        list(&server, &of(group, plural), &[]);
    }
    list(&server, &format!("{place}/services"), &[]);
    list(&server, &format!("{place}/configmaps"), &[]);
    server
}

fn read(server: &FakeApiServer, namespace: &str, marks: &Marks) -> SideRead {
    read_with(server, namespace, Ok(None), marks)
}

/// The same, with the version of the ExternalSecrets.
fn read_with(
    server: &FakeApiServer,
    namespace: &str,
    version: Result<Option<&str>, GapWhy>,
    marks: &Marks,
) -> SideRead {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    let read = read_side(server, namespace, version, marks);
    let bounded = async { tokio::time::timeout(std::time::Duration::from_secs(20), read).await };
    runtime.block_on(bounded).expect("read in time")
}

#[test]
fn a_side_is_read_without_the_content_of_a_secret() {
    let scaler = json!({"metadata": {"name": "api"}, "spec": {
        "scaleTargetRef": {"kind": "Deployment", "name": "api"},
        "minReplicas": 3, "maxReplicas": 10}});
    let path = "/apis/autoscaling/v2/namespaces/shop/horizontalpodautoscalers";
    let left = cluster("shop", "1.0.0", |server| {
        let body = json!({"kind": "List", "items": [scaler]}).to_string();
        let first = RouteMatch::get(path).query("limit", "500");
        server.always(first, FakeResponse::json(200, &body));
    });
    let own = ("sh.helm.release.v1.shop.v3", "helm.sh/release.v1", "5d");
    let token = ("default-token", "kubernetes.io/service-account-token", "5d");
    let rows = [("db", "Opaque", "5d"), ("live", "Opaque", "2d"), own, token];
    secrets(&left, "shop", &rows, &["shop"]);
    let right = cluster("shop-staging", "1.1.0", |_| {});
    secrets(
        &right,
        "shop-staging",
        &[("db", "kubernetes.io/basic-auth", "5d")],
        &["shop"],
    );
    let marks = Marks::default();
    let answer = compare(
        (place("shop"), read(&left, "shop", &marks)),
        (place("shop-staging"), read(&right, "shop-staging", &marks)),
    );
    let differ: Vec<(ComparedKind, Vec<String>)> = answer
        .differ
        .iter()
        .map(|own| (own.kind, own.lines.iter().map(line).collect()))
        .collect();
    let lines = |own: &str| vec![own.to_string()];
    assert_eq!(
        differ,
        [
            (DEPLOYMENT, lines("Replicas: 3..10 | 1")),
            (
                ComparedKind::Secret,
                lines("SecretType: Opaque | kubernetes.io/basic-auth")
            ),
            (ComparedKind::Release, lines("Chart shop: 1.0.0 | 1.1.0")),
        ]
    );
    assert_eq!(answer.lone.len(), 1);
    assert_eq!(answer.lone[0].key.name, "live");
    assert_eq!(answer.lone[0].detail.as_deref(), Some("Opaque"));
    assert!(answer.gaps.is_empty(), "{:?}", answer.gaps);
    for request in left.requests() {
        assert_eq!(request.method, "GET", "{}", request.path);
        if request.path.ends_with("/secrets") {
            let accept = request.accept().unwrap_or_default();
            let reduced = accept.contains("as=Table") || accept.contains("PartialObjectMetadata");
            assert!(reduced, "{accept}");
        }
    }
}

#[test]
fn a_refusal_is_one_kind_less() {
    let left = cluster("shop", "1.0.0", |_| {});
    secrets(&left, "shop", &[], &[]);
    let right = cluster("shop", "1.0.0", |server| {
        for path in [
            "/api/v1/namespaces/shop/secrets",
            "/apis/apps/v1/namespaces/shop/deployments",
        ] {
            let no = FakeResponse::kube_status(403, "Forbidden", "no");
            server.always(RouteMatch::get(path).query("limit", "500"), no);
        }
    });
    let marks = Marks::default();
    let elsewhere = Place {
        context: "eks-francfort".to_string(),
        ..place("shop")
    };
    let answer = compare(
        (place("shop"), read(&left, "shop", &marks)),
        (elsewhere, read(&right, "shop", &marks)),
    );
    // The Deployment of the left side is not said to be on one side only.
    assert!(answer.differ.is_empty() && answer.lone.is_empty());
    let gaps: Vec<ComparedRead> = answer.gaps.iter().map(|own| own.read).collect();
    assert_eq!(
        gaps,
        [
            ComparedRead::Kind(DEPLOYMENT),
            ComparedRead::Kind(ComparedKind::Secret),
            ComparedRead::Kind(ComparedKind::Release),
        ]
    );
    let gap = &answer.gaps[0];
    assert_eq!((gap.side, gap.why), (Side::Right, GapWhy::Forbidden));
    assert_eq!(gap.user.as_deref(), Some("jean"));
    assert_eq!(
        gap.command.as_deref(),
        Some("kubectl auth can-i list deployments.apps --namespace=shop --context=eks-francfort")
    );
}

#[test]
fn a_version_the_app_does_not_read_is_not_an_absence() {
    let marks = Marks::default();
    let left = cluster("shop", "1.0.0", |server| {
        let own = json!({"metadata": {"name": "db"}, "spec": {}});
        let path = "/apis/external-secrets.io/v1/namespaces/shop/externalsecrets";
        list(server, path, &[own]);
    });
    secrets(&left, "shop", &[], &[]);
    let right = cluster("shop", "1.0.0", |_| {});
    secrets(&right, "shop", &[], &[]);
    let answer = compare(
        (
            place("shop"),
            read_with(&left, "shop", Ok(Some("v1")), &marks),
        ),
        (
            place("shop"),
            read_with(&right, "shop", Err(GapWhy::Failed), &marks),
        ),
    );
    assert!(answer.lone.is_empty(), "{:?}", answer.lone);
    let kind = ComparedRead::Kind(ComparedKind::ExternalSecret);
    assert_eq!(answer.gaps.len(), 1);
    assert_eq!(
        (answer.gaps[0].side, answer.gaps[0].read),
        (Side::Right, kind)
    );
}

/// Without a network each side is asked for and nothing comes. What the cluster does not serve
/// is not asked for, and is not an answer.
#[test]
fn a_side_that_answers_nothing_was_not_read() {
    let marks = Marks::default();
    let away = |version: Result<Option<&str>, GapWhy>| {
        let server = FakeApiServer::new();
        let none = TransportError::Unreachable {
            server: "https://cluster.test".to_string(),
            reason: "no route".to_string(),
        };
        let place = "/api/v1/namespaces/shop";
        server.always(RouteMatch::get(place), FakeResponse::fail(none));
        read_with(&server, "shop", version, &marks)
    };
    let here = || {
        let server = cluster("shop", "1.0.0", |_| {});
        read(&server, "shop", &marks)
    };
    let gone = SideRead::default;
    for (left, right, nothing_read) in [
        (away(Ok(None)), away(Ok(None)), true),
        (away(Ok(Some("v1"))), away(Err(GapWhy::Failed)), true),
        (here(), away(Ok(None)), false),
        (away(Ok(None)), here(), false),
        (gone(), away(Ok(None)), false),
    ] {
        let answer = compare((place("shop"), left), (place("shop"), right));
        assert_eq!(answer.nothing_read, nothing_read, "{:?}", answer.gaps);
    }
}

#[test]
fn the_age_of_a_secret_says_which_one_is_the_newest() {
    let marks = Marks::default();
    let of = |rows: &[(&str, &str, &str)]| {
        let server = cluster("shop", "1.0.0", |_| {});
        secrets(&server, "shop", rows, &[]);
        read(&server, "shop", &marks)
    };
    let left = of(&[
        ("token-7g2k9d8h5t", "Opaque", "3h20m"),
        ("token-bf4h6m8k2t", "Opaque", "2d"),
    ]);
    let right = of(&[("token-ccd4hh79t5", "Opaque", "45s")]);
    let answer = compare((place("shop"), left), (place("shop"), right));
    let same = answer
        .same
        .iter()
        .find(|own| own.kind == ComparedKind::Secret);
    assert_eq!(
        same.expect("the Secret is there").names,
        ["token-7g2k9d8h5t"]
    );
    assert_eq!(answer.aside.len(), 1);
}

#[test]
fn a_namespace_that_does_not_exist_is_said_and_not_read() {
    let server = FakeApiServer::new();
    server.always(
        RouteMatch::get("/api/v1/namespaces/gone"),
        FakeResponse::kube_status(404, "NotFound", "no"),
    );
    let gone = read(&server, "gone", &Marks::default());
    assert_eq!(server.requests().len(), 1);
    let here = SideRead {
        exists: true,
        ..SideRead::default()
    };
    assert_eq!(absent(&here, &gone), [Side::Right]);
}
