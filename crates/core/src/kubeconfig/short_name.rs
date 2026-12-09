//! The short cluster name typed to confirm a dangerous action.

use super::ContextEntry;

/// The short cluster name typed to confirm a dangerous action.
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

/// The name to type for `entry`: its short cluster name, or the full context name when
/// another context of `all` has the same short name.
pub fn confirmation_name(entry: &ContextEntry, all: &[ContextEntry]) -> String {
    let short = short_cluster_name(&entry.name, &entry.cluster);
    let shared = all.iter().any(|other| {
        other.name != entry.name && short_cluster_name(&other.name, &other.cluster) == short
    });
    if shared { entry.name.clone() } else { short }
}

/// The name to type to confirm a dangerous action on a context, with what the dialog
/// shows next to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfirmationName {
    /// The full context name.
    pub context: String,
    /// The short cluster name extracted by format ([`short_cluster_name`]).
    pub short: String,
    /// The name to type: `short`, or the full context name when `ambiguous`.
    pub expected: String,
    /// Another context of the kubeconfig has the same short name: the full name must be
    /// typed.
    pub ambiguous: bool,
}

/// The [`ConfirmationName`] of `entry` among `all` (the same rule as
/// [`confirmation_name`]).
pub fn confirmation_target(entry: &ContextEntry, all: &[ContextEntry]) -> ConfirmationName {
    let short = short_cluster_name(&entry.name, &entry.cluster);
    let expected = confirmation_name(entry, all);
    ConfirmationName {
        context: entry.name.clone(),
        ambiguous: expected != short,
        short,
        expected,
    }
}

/// Whether the text typed in the confirmation dialog confirms the action: exactly the
/// expected name, nothing trimmed, no case folded. The UI never
/// decides; the host calls this.
pub fn confirmation_matches(expected: &str, typed: &str) -> bool {
    !expected.is_empty() && expected == typed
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
            let target = confirmation_target(&one, std::slice::from_ref(&one));
            assert_eq!(target.short, short, "{context}");
            assert_eq!(target.expected, short, "{context}");
            assert!(!target.ambiguous, "{context}");
            assert_eq!(target.context, context);
        }
    }

    #[test]
    fn a_shared_short_name_asks_for_the_full_name() {
        let all = [
            entry("arn:aws:eks:eu-west-1:1:cluster/payments", "a"),
            entry("arn:aws:eks:us-east-1:2:cluster/payments", "b"),
        ];
        let target = confirmation_target(&all[0], &all);
        assert_eq!(target.short, "payments");
        assert_eq!(target.expected, all[0].name);
        assert!(target.ambiguous);
    }

    #[test]
    fn only_the_exact_name_confirms() {
        assert!(confirmation_matches("payments", "payments"));
        assert!(!confirmation_matches("payments", "Payments"));
        assert!(!confirmation_matches("payments", " payments"));
        assert!(!confirmation_matches("payments", "payments\n"));
        assert!(!confirmation_matches("payments", "pay"));
        assert!(!confirmation_matches("", ""));
    }
}
