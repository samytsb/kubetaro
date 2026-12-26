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
