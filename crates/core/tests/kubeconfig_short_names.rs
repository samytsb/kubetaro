//! The short cluster name of a context (the SHORT NAME column of `kd contexts`): the
//! table of context formats (EKS, GKE, eksctl, kubeadm, OpenShift), and the fallback to
//! the full context name when two contexts share a short name.

use std::path::PathBuf;

use kd_core::kubeconfig::{ContextEntry, short_cluster_name, unique_short_name};
use serde::Deserialize;

/// One row of `short-names.yaml`.
#[derive(Deserialize)]
struct Row {
    context: String,
    cluster: String,
    short: String,
    format: String,
}

fn entry(name: &str, cluster: &str) -> ContextEntry {
    ContextEntry {
        name: name.to_string(),
        cluster: cluster.to_string(),
        user: "u".to_string(),
        namespace: None,
        server: None,
        defined_in: PathBuf::from("/fixtures/config"),
    }
}

#[test]
fn every_context_format_of_the_table() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/kubeconfig/short-names.yaml");
    let text = std::fs::read_to_string(&path).expect("table fixture");
    let rows: Vec<Row> = serde_saphyr::from_str(&text).expect("valid table");
    assert!(rows.len() >= 5);
    for row in rows {
        assert_eq!(
            short_cluster_name(&row.context, &row.cluster),
            row.short,
            "{}",
            row.format
        );
    }
}

#[test]
fn a_shared_short_name_falls_back_to_the_full_context_name() {
    let admin = entry("admin@payments", "payments");
    let reader = entry("reader@payments", "payments");
    let other = entry("gke_project_europe-west1-b_checkout", "x");
    let all = [admin.clone(), reader.clone(), other.clone()];

    assert_eq!(unique_short_name(&admin, &all), "admin@payments");
    assert_eq!(unique_short_name(&reader, &all), "reader@payments");
    assert_eq!(unique_short_name(&other, &all), "checkout");
    // Alone in the list (or with itself only), the short name is enough.
    assert_eq!(
        unique_short_name(&admin, std::slice::from_ref(&admin)),
        "payments"
    );
}

#[test]
fn an_eks_arn_in_the_cluster_name_and_an_alias_share_the_short_name() {
    let arn = "arn:aws:eks:eu-west-1:123456789012:cluster/payments";
    let full = entry(arn, arn);
    let alias = entry("payments-prod", arn);
    let all = [full.clone(), alias.clone()];
    assert_eq!(unique_short_name(&full, &all), arn);
    assert_eq!(unique_short_name(&alias, &all), "payments-prod");
}

#[test]
fn near_misses_keep_the_cluster_name() {
    for (context, cluster) in [
        ("arn:aws:eks:eu-west-1:123456789012:nodegroup/x", "c1"),
        ("arn:aws:eks:eu-west-1:123456789012:cluster/", "c2"),
        ("gke__zone_name", "c3"),
        ("alice@payments.eksctl.io", "c4"),
        ("alice@pay.ments.eu-west-1.eksctl.io", "c5"),
    ] {
        assert_eq!(short_cluster_name(context, cluster), cluster, "{context}");
    }
}
