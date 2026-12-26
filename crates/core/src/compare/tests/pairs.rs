//! Which object is which one, and what a name that points to one is worth.

use super::*;

const CONFIG: ComparedKind = ComparedKind::ConfigMap;

fn config(name: &str, at: &str, level: &str) -> (ComparedKind, Value) {
    let object = json!({
        "metadata": {"name": name, "creationTimestamp": format!("2026-12-{at}T00:00:00Z")},
        "data": {"level": level},
    });
    (CONFIG, object)
}

fn labelled(kind: ComparedKind, name: &str, app: &str) -> (ComparedKind, Value) {
    let labels = json!({"app.kubernetes.io/name": app});
    (kind, json!({"metadata": {"name": name, "labels": labels}}))
}

fn mounts(name: &str) -> (ComparedKind, Value) {
    let object = deployment("api", |own| {
        own["spec"]["template"]["spec"]["volumes"] =
            json!([{"name": "config", "configMap": {"name": name}}]);
    });
    (DEPLOYMENT, object)
}

fn differ(answer: &Comparison) -> Vec<(&str, &str, Vec<String>)> {
    let own = |own: &'_ ComparedObject| own.lines.iter().map(line).collect();
    answer
        .differ
        .iter()
        .map(|object| {
            let names = (object.left.name.as_str(), object.right.name.as_str());
            (names.0, names.1, own(object))
        })
        .collect()
}

fn lone(answer: &Comparison) -> Vec<(&str, Side)> {
    let own = answer.lone.iter();
    own.map(|own| (own.key.name.as_str(), own.side)).collect()
}

const OLD: &str = "api-config-7g2k9d8h5t";
const NEW: &str = "api-config-bf4h6m8k2t";

#[test]
fn the_hash_a_workload_uses_is_the_one_compared() {
    // The left side was rolled back: the newest ConfigMap is not the one that runs.
    let answer = compared(
        vec![
            config(OLD, "01", "debug"),
            config(NEW, "10", "info"),
            mounts(OLD),
        ],
        vec![config(NEW, "10", "info"), mounts(NEW)],
    );
    let lines = vec!["Key level: hidden | hidden".to_string()];
    assert_eq!(differ(&answer), [(OLD, NEW, lines)]);
    let aside = SetAside {
        side: Side::Left,
        total: 1,
    };
    assert_eq!(answer.aside, [aside], "and the other one is counted");
    assert!(answer.lone.is_empty(), "{:?}", answer.lone);
}

#[test]
fn a_hash_nobody_uses_leaves_the_place_to_the_newest() {
    let answer = compared(
        vec![config(NEW, "10", "info"), config(OLD, "01", "debug")],
        vec![config("api-config-ccd4hh79t5", "02", "info")],
    );
    assert_eq!((answer.same_total(), answer.differ_total), (1, 0));
    assert_eq!(answer.same[0].names, [NEW]);
    assert_eq!(answer.aside.len(), 1);
}

#[test]
fn a_reference_to_another_hash_is_not_the_same() {
    // Two workloads of the left side run two contents: one of them only is compared.
    let worker = |(kind, mut object): (ComparedKind, Value)| {
        object["metadata"]["name"] = json!("worker");
        (kind, object)
    };
    let answer = compared(
        vec![
            config(OLD, "01", "debug"),
            config(NEW, "10", "info"),
            mounts(NEW),
            worker(mounts(OLD)),
        ],
        vec![config(NEW, "10", "info"), mounts(NEW), worker(mounts(NEW))],
    );
    let lines = vec![format!("Volume config: ConfigMap:{OLD} | ConfigMap:{NEW}")];
    assert_eq!(differ(&answer), [("worker", "worker", lines)]);
    assert_eq!(lone(&answer), [(OLD, Side::Left)], "in no silence");
    assert!(answer.aside.is_empty(), "both are used");
    // Nothing was compared: another hash is another content.
    let lines = lines_of(DEPLOYMENT, mounts(OLD).1, mounts(NEW).1);
    assert_eq!(lines.len(), 1);
}

#[test]
fn a_plain_name_pairs_before_one_with_a_hash() {
    let answer = compared(
        vec![
            config("api-config", "01", "debug"),
            config(NEW, "10", "info"),
        ],
        vec![config("api-config", "01", "debug")],
    );
    assert_eq!((answer.same_total(), answer.differ_total), (1, 0));
    assert_eq!(lone(&answer), [(NEW, Side::Left)]);
}

#[test]
fn a_label_two_objects_have_pairs_none_of_them() {
    let of = |names: [&str; 2]| {
        names
            .map(|name| labelled(DEPLOYMENT, name, "shop"))
            .to_vec()
    };
    let answer = compared(of(["api", "worker"]), of(["api", "cron"]));
    assert_eq!(answer.same_total(), 1);
    assert_eq!(
        lone(&answer),
        [("cron", Side::Right), ("worker", Side::Left)]
    );
}

#[test]
fn every_name_of_an_object_follows_its_pair() {
    let side = |suffix: &str, hash: &str| {
        let own = |name: &str| format!("{name}{suffix}");
        let hashed = |name: &str| format!("{name}-{hash}");
        let mut search = labelled(ComparedKind::StatefulSet, &own("search"), "search");
        search.1["spec"] = json!({
            "serviceName": own("search"),
            "template": {"spec": {
                "imagePullSecrets": [{"name": hashed("pull")}],
                "containers": [{"name": "db", "image": "search:1", "envFrom": [
                    {"configMapRef": {"name": own("search-env")}},
                    {"secretRef": {"name": hashed("token")}},
                ]}],
                "volumes": [{"name": "all", "projected": {"sources": [
                    {"configMap": {"name": own("search-env")}},
                    {"secret": {"name": hashed("token")}},
                ]}}],
            }},
        });
        let mut ingress = labelled(ComparedKind::Ingress, &own("search"), "search");
        ingress.1["spec"] = json!({"tls": [{"hosts": ["a.test"], "secretName": hashed("tls")}]});
        vec![
            search,
            ingress,
            labelled(ComparedKind::Service, &own("search"), "search"),
            labelled(CONFIG, &own("search-env"), "search"),
        ]
    };
    let marks = Marks::default();
    let read = |suffix: &str, hash: &str| {
        let mut read = super::side(side(suffix, hash), &marks);
        let secrets = ["pull", "token", "tls"].map(|name| Reduced {
            name: format!("{name}-{hash}"),
            ..Reduced::default()
        });
        read.kinds.insert(ComparedKind::Secret, Ok(secrets.into()));
        read
    };
    let answer = compare(
        (place("shop"), read("", "7g2k9d8h5t")),
        (place("shop-staging"), read("-staging", "bf4h6m8k2t")),
    );
    assert!(answer.differ.is_empty(), "{:?}", differ(&answer));
    assert_eq!((answer.same_total(), answer.lone_total), (7, 0));
}

#[test]
fn a_name_the_other_side_does_not_have_is_said() {
    // The Service and the ConfigMap of the right side have other names, and what points to them
    // was copied as it was.
    let side = |suffix: &str| {
        let own = |name: &str| format!("{name}{suffix}");
        let backend = json!({"service": {"name": "shop", "port": {"number": 80}}});
        let web = json!({"metadata": {"name": "web"}, "spec": {"rules": [
            {"host": "a.test", "http": {"paths": [{"path": "/", "backend": backend}]}}]}});
        vec![
            (ComparedKind::Ingress, web),
            mounts("shop-env"),
            labelled(ComparedKind::Service, &own("shop"), "shop"),
            labelled(CONFIG, &own("shop-env"), "shop"),
        ]
    };
    let lines = |line: &str| vec![line.to_string()];
    let volume = "Volume config: ConfigMap:shop-env | ConfigMap:shop-env";
    let route = "Route /: Service:shop/80 | Service:shop/80";
    for (left, right) in [("", "-staging"), ("-staging", "")] {
        let answer = compared(side(left), side(right));
        assert_eq!(
            differ(&answer),
            [("api", "api", lines(volume)), ("web", "web", lines(route))],
            "{left} beside {right}"
        );
    }
    assert!(compared(side(""), side("")).differ.is_empty());
}

/// Two sides, `kind` refused on the right one.
fn refused(kind: ComparedKind, left: Objects, right: Objects) -> Comparison {
    let marks = Marks::default();
    let (left, mut right) = (super::side(left, &marks), super::side(right, &marks));
    right.kinds.insert(kind, Err(GapWhy::Forbidden));
    compare((place("shop"), left), (place("shop-staging"), right))
}

#[test]
fn the_names_of_a_kind_that_was_refused_are_no_difference() {
    let reads = |names: &[&str]| {
        let object = container(|own| {
            let from = names.iter();
            let from = from.map(|name| json!({"secretRef": {"name": name}}));
            own["envFrom"] = from.collect();
            own["env"] = json!([{"name": "DB", "valueFrom": {
                "secretKeyRef": {"name": names[0], "key": "url"}}}]);
        });
        vec![(DEPLOYMENT, object)]
    };
    let secret = ComparedKind::Secret;
    let (here, there) = ("db-7g2k9d8h5t", "db-bf4h6m8k2t");
    let answer = refused(secret, reads(&[here]), reads(&[there]));
    assert!(answer.differ.is_empty(), "{:?}", differ(&answer));
    assert_eq!(answer.gaps.len(), 1);
    assert!(!answer.gaps[0].unchecked, "each name has its pair");
    // Two of them on a side: which one it is cannot be told.
    let answer = refused(secret, reads(&[here, "db-ccd4hh79t5"]), reads(&[there]));
    assert_eq!(answer.differ_total, 1);
    assert!(answer.gaps[0].unchecked);
}

#[test]
fn the_page_says_that_names_could_not_be_checked() {
    let kind = ComparedKind::Service;
    let side = |name: &str| {
        let object = json!({"metadata": {"name": "web"}, "spec": {"defaultBackend":
            {"service": {"name": name, "port": {"number": 80}}}}});
        vec![
            (ComparedKind::Ingress, object),
            labelled(kind, name, "search"),
        ]
    };
    let answer = refused(kind, side("search"), side("search-staging"));
    assert_eq!(answer.differ_total, 1);
    assert!(answer.gaps[0].unchecked);
    let answer = refused(kind, side("search"), side("search"));
    assert_eq!(answer.differ_total, 0);
    assert!(!answer.gaps[0].unchecked);
    // One side only names a Service: there is no other name it could be.
    let answer = refused(kind, side("search"), Vec::new());
    assert!(!answer.gaps[0].unchecked);
}
