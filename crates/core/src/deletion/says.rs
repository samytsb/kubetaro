//! What the controllers of Kubernetes write in the conditions of a Namespace, taken apart.
//! The texts are those of its namespace controller; one that does not read as expected says
//! nothing more than itself.

/// The most kinds and groups taken from one message.
const MAX_PARTS: usize = 50;

/// The kinds that remain, from the message of `NamespaceContentRemaining`: `plural.group` and
/// how many (`Some resources are remaining: pods. has 3 resource instances, …`).
pub(super) fn remaining(message: &str) -> Vec<(String, u32)> {
    let Some((_, list)) = message.split_once(": ") else {
        return Vec::new();
    };
    list.split(", ")
        .filter_map(|part| {
            let (resource, rest) = part.trim().split_once(" has ")?;
            let count = rest.split_whitespace().next()?.parse().ok()?;
            // The core group is empty: `pods.`.
            let resource = resource.trim_end_matches('.');
            is_name(resource).then(|| (resource.to_string(), count))
        })
        .take(MAX_PARTS)
        .collect()
}

/// The groups of the API that do not answer, from the message of
/// `NamespaceDeletionDiscoveryFailure` (`…: metrics.k8s.io/v1beta1: the server is currently
/// unable to handle the request`): `group/version`, once each.
pub(super) fn failing_groups(message: &str) -> Vec<String> {
    let mut groups: Vec<String> = Vec::new();
    for word in message.split_whitespace() {
        let word = word.trim_end_matches([':', ',']);
        let known = groups.iter().any(|group| group == word);
        if is_group_version(word) && !known && groups.len() < MAX_PARTS {
            groups.push(word.to_string());
        }
    }
    groups
}

/// Whether the message of `NamespaceDeletionContentFailure` only says that objects are still
/// there: the controller writes it as an error while they go away.
pub(super) fn only_waits(message: &str) -> bool {
    message.contains("unexpected items still remain in namespace")
}

/// The name of the APIService of `group/version` (`v1beta1.metrics.k8s.io`).
pub(super) fn api_service_name(group_version: &str) -> Option<String> {
    let (group, version) = group_version.split_once('/')?;
    Some(format!("{version}.{group}"))
}

/// Lower-case letters, digits, `-` and `.`: a part of a name in the API.
fn is_name(text: &str) -> bool {
    !text.is_empty()
        && text.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'.')
        })
}

fn is_group_version(text: &str) -> bool {
    let Some((group, version)) = text.split_once('/') else {
        return false;
    };
    let digits = version.strip_prefix('v').unwrap_or_default();
    group.contains('.')
        && is_name(group)
        && is_name(version)
        && digits.starts_with(|first: char| first.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kinds_that_remain_are_counted() {
        let message = "Some resources are remaining: persistentvolumeclaims. has 1 resource \
            instances, pods. has 3 resource instances, widgets.example.com has 12 resource \
            instances";
        assert_eq!(
            remaining(message),
            [
                ("persistentvolumeclaims".to_string(), 1),
                ("pods".to_string(), 3),
                ("widgets.example.com".to_string(), 12),
            ]
        );
        assert_eq!(remaining("All content successfully removed"), []);
        assert_eq!(remaining("Remaining: ../secrets has 2 instances"), []);
    }

    #[test]
    fn the_groups_that_do_not_answer_are_named_once() {
        let message = "Discovery failed for some groups, 2 failing: unable to retrieve the \
            complete list of server APIs: custom.metrics.k8s.io/v1beta1: stale GroupVersion \
            discovery: custom.metrics.k8s.io/v1beta1, metrics.k8s.io/v1beta1: the server is \
            currently unable to handle the request";
        assert_eq!(
            failing_groups(message),
            ["custom.metrics.k8s.io/v1beta1", "metrics.k8s.io/v1beta1"]
        );
        assert_eq!(
            api_service_name("metrics.k8s.io/v1beta1").as_deref(),
            Some("v1beta1.metrics.k8s.io")
        );
        assert!(failing_groups("Get https://10.0.0.1/apis: timeout and/or refused").is_empty());
    }

    #[test]
    fn an_error_that_only_says_objects_are_there_is_told_apart() {
        assert!(only_waits(
            "Failed to delete all resource types, 1 remaining: unexpected items still remain in \
             namespace: shop for gvr: /v1, Resource=pods"
        ));
        assert!(!only_waits(
            "Failed to delete all resource types, 1 remaining: Internal error occurred: failed \
             calling webhook \"check.example.com\""
        ));
    }
}
