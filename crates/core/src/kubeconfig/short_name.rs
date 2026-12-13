//! The short cluster name of a context: the SHORT NAME column of `kd contexts`.

use super::ContextEntry;

/// The short cluster name of a context.
///
/// The context name is tried first, then the cluster entry name, against three formats:
/// - EKS ARN `arn:aws:eks:<region>:<account>:cluster/<name>`: the segment after
///   `cluster/`;
/// - GKE `gke_<project>_<zone>_<cluster>`: the last field;
/// - eksctl `<user>@<cluster>.<region>.eksctl.io`: the part between `@` and the region.
///
/// Otherwise (kubeadm, OpenShift, any other format) it is the cluster entry name, or the
/// context name when the cluster entry name is empty.
pub fn short_cluster_name(context_name: &str, cluster_name: &str) -> String {
    [context_name, cluster_name]
        .into_iter()
        .find_map(extract)
        .unwrap_or(if cluster_name.is_empty() {
            context_name
        } else {
            cluster_name
        })
        .to_string()
}

/// The short name of `entry` that names it alone among `all`: its short cluster name,
/// or the full context name when another context of `all` has the same short name.
pub fn unique_short_name(entry: &ContextEntry, all: &[ContextEntry]) -> String {
    let short = short_cluster_name(&entry.name, &entry.cluster);
    let shared = all.iter().any(|other| {
        other.name != entry.name && short_cluster_name(&other.name, &other.cluster) == short
    });
    if shared { entry.name.clone() } else { short }
}

/// The short name of `name` when it has one of the known formats.
fn extract(name: &str) -> Option<&str> {
    eks_arn(name).or_else(|| gke(name)).or_else(|| eksctl(name))
}

/// `arn:<partition>:eks:<region>:<account>:cluster/<name>`.
fn eks_arn(name: &str) -> Option<&str> {
    let fields: Vec<&str> = name.splitn(6, ':').collect();
    match fields.as_slice() {
        ["arn", partition, "eks", _region, _account, resource] if partition.starts_with("aws") => {
            resource
                .strip_prefix("cluster/")
                .filter(|cluster| is_simple_name(cluster))
        }
        _ => None,
    }
}

/// `gke_<project>_<zone>_<cluster>`: project IDs, zones and cluster names hold no `_`, so
/// exactly four fields are expected (anything else is ambiguous).
fn gke(name: &str) -> Option<&str> {
    let fields: Vec<&str> = name.split('_').collect();
    match fields.as_slice() {
        ["gke", project, zone, cluster]
            if !project.is_empty() && !zone.is_empty() && is_simple_name(cluster) =>
        {
            Some(cluster)
        }
        _ => None,
    }
}

/// `<user>@<cluster>.<region>.eksctl.io` (the user may itself hold `@`), or the cluster
/// entry `<cluster>.<region>.eksctl.io`. EKS cluster names hold no `.`.
fn eksctl(name: &str) -> Option<&str> {
    let host = name.rsplit_once('@').map_or(name, |(_, host)| host);
    let rest = host.strip_suffix(".eksctl.io")?;
    let (cluster, region) = rest.rsplit_once('.')?;
    let region_like = region.contains('-') && !region.contains('.');
    (region_like && is_simple_name(cluster)).then_some(cluster)
}

/// A non-empty name of letters, digits, `-` and `_` (no separator of another format).
fn is_simple_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn entry(name: &str, cluster: &str) -> ContextEntry {
        ContextEntry {
            name: name.to_string(),
            cluster: cluster.to_string(),
            user: "user".to_string(),
            namespace: None,
            server: None,
            defined_in: PathBuf::from("/kubeconfig"),
        }
    }

    #[test]
    fn the_short_name_follows_the_format_of_the_context() {
        // EKS, GKE, eksctl, kubeadm, OpenShift.
        let cases = [
            (
                "arn:aws:eks:eu-west-1:123456789012:cluster/payments",
                "arn:aws:eks:eu-west-1:123456789012:cluster/payments",
                "payments",
            ),
            (
                "gke_my-project_europe-west1-b_prod",
                "gke_my-project_europe-west1-b_prod",
                "prod",
            ),
            (
                "jane@billing.eu-west-1.eksctl.io",
                "billing.eu-west-1.eksctl.io",
                "billing",
            ),
            ("kubernetes-admin@kubernetes", "kubernetes", "kubernetes"),
            (
                "default/api-ocp-example-com:6443/kube:admin",
                "api-ocp-example-com:6443",
                "api-ocp-example-com:6443",
            ),
        ];
        for (context, cluster, short) in cases {
            let one = entry(context, cluster);
            assert_eq!(short_cluster_name(context, cluster), short, "{context}");
            assert_eq!(
                unique_short_name(&one, std::slice::from_ref(&one)),
                short,
                "{context}"
            );
        }
    }

    #[test]
    fn a_shared_short_name_gives_the_full_name() {
        let all = [
            entry("arn:aws:eks:eu-west-1:1:cluster/payments", "a"),
            entry("arn:aws:eks:us-east-1:2:cluster/payments", "b"),
        ];
        assert_eq!(
            short_cluster_name(&all[0].name, &all[0].cluster),
            "payments"
        );
        assert_eq!(unique_short_name(&all[0], &all), all[0].name);
    }
}
