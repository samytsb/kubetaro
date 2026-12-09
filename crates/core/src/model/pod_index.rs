//! Reverse indexes of the Pods of the state: by node, by service account and by
//! PersistentVolumeClaim (the generic browser shows "the Pods of this Node", "the Pods
//! using this ServiceAccount", "the Pods mounting this claim").
//!
//! The engine keeps one [`PodIndex`] up to date delta by delta; the group hooks of
//! [`crate::kinds`] read it.

use std::collections::{BTreeMap, BTreeSet};

use kd_api::ObjectKey;

use super::pod::Pod;
use super::state::State;

/// The Pods of the state, by node name, by `namespace/serviceAccount` and by
/// `namespace/claim`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PodIndex {
    by_node: BTreeMap<String, BTreeSet<ObjectKey>>,
    by_service_account: BTreeMap<(String, String), BTreeSet<ObjectKey>>,
    by_claim: BTreeMap<(String, String), BTreeSet<ObjectKey>>,
    /// What each Pod was indexed under, to remove it again.
    entries: BTreeMap<ObjectKey, PodEntry>,
}

/// The index entries of one Pod.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct PodEntry {
    node: Option<String>,
    service_account: Option<(String, String)>,
    claims: Vec<(String, String)>,
}

impl PodIndex {
    /// An empty index.
    pub fn new() -> Self {
        PodIndex::default()
    }

    /// The index of every Pod of `state`.
    pub fn from_state(state: &State) -> Self {
        let mut index = PodIndex::new();
        for (key, pod) in &state.pods {
            index.update(key, Some(pod));
        }
        index
    }

    /// Indexes a Pod again (`Some`), or removes it (`None`).
    pub fn update(&mut self, key: &ObjectKey, pod: Option<&Pod>) {
        if let Some(old) = self.entries.remove(key) {
            if let Some(node) = old.node {
                remove_from(&mut self.by_node, &node, key);
            }
            if let Some(account) = old.service_account {
                remove_from(&mut self.by_service_account, &account, key);
            }
            for claim in old.claims {
                remove_from(&mut self.by_claim, &claim, key);
            }
        }
        let Some(pod) = pod else {
            return;
        };
        let namespace = key.namespace.clone().unwrap_or_default();
        let entry = PodEntry {
            node: pod.node_name.as_ref().map(|node| node.to_string()),
            // The API server sets `default` when the spec names none.
            service_account: Some((
                namespace.clone(),
                pod.service_account
                    .as_ref()
                    .map_or_else(|| "default".to_string(), |account| account.to_string()),
            )),
            claims: pod
                .pvc_claims
                .iter()
                .map(|claim| (namespace.clone(), claim.to_string()))
                .collect(),
        };
        if let Some(node) = &entry.node {
            self.by_node
                .entry(node.clone())
                .or_default()
                .insert(key.clone());
        }
        if let Some(account) = &entry.service_account {
            self.by_service_account
                .entry(account.clone())
                .or_default()
                .insert(key.clone());
        }
        for claim in &entry.claims {
            self.by_claim
                .entry(claim.clone())
                .or_default()
                .insert(key.clone());
        }
        self.entries.insert(key.clone(), entry);
    }

    /// The Pods scheduled on a node.
    pub fn pods_on_node(&self, node: &str) -> Vec<ObjectKey> {
        collect(self.by_node.get(node))
    }

    /// The Pods that run as a service account of a namespace.
    pub fn pods_of_service_account(&self, namespace: &str, account: &str) -> Vec<ObjectKey> {
        collect(
            self.by_service_account
                .get(&(namespace.to_string(), account.to_string())),
        )
    }

    /// The Pods that mount a PersistentVolumeClaim of a namespace.
    pub fn pods_of_claim(&self, namespace: &str, claim: &str) -> Vec<ObjectKey> {
        collect(
            self.by_claim
                .get(&(namespace.to_string(), claim.to_string())),
        )
    }
}

fn remove_from<K: Ord + Clone>(
    map: &mut BTreeMap<K, BTreeSet<ObjectKey>>,
    entry: &K,
    key: &ObjectKey,
) {
    if let Some(keys) = map.get_mut(entry) {
        keys.remove(key);
        if keys.is_empty() {
            map.remove(entry);
        }
    }
}

fn collect(keys: Option<&BTreeSet<ObjectKey>>) -> Vec<ObjectKey> {
    keys.map(|keys| keys.iter().cloned().collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::interner::Sym;
    use crate::model::meta::Meta;
    use kd_api::Kind;

    fn pod(node: &str, account: Option<&str>, claims: &[&str]) -> Pod {
        Pod {
            meta: Meta {
                name: Sym::new("web-0"),
                namespace: Some(Sym::new("shop")),
                ..Meta::default()
            },
            node_name: Some(Sym::new(node)),
            service_account: account.map(Sym::new),
            pvc_claims: claims.iter().map(|claim| Sym::new(claim)).collect(),
            ..Pod::default()
        }
    }

    #[test]
    fn pods_are_found_by_node_account_and_claim_and_move() {
        let key = ObjectKey::namespaced(Kind::Pod, "shop", "web-0");
        let mut index = PodIndex::new();
        index.update(&key, Some(&pod("node-a", None, &["data-web-0"])));
        assert_eq!(index.pods_on_node("node-a"), vec![key.clone()]);
        assert_eq!(
            index.pods_of_service_account("shop", "default"),
            vec![key.clone()]
        );
        assert_eq!(index.pods_of_claim("shop", "data-web-0"), vec![key.clone()]);

        index.update(&key, Some(&pod("node-b", Some("web"), &[])));
        assert!(index.pods_on_node("node-a").is_empty());
        assert_eq!(index.pods_on_node("node-b"), vec![key.clone()]);
        assert_eq!(
            index.pods_of_service_account("shop", "web"),
            vec![key.clone()]
        );
        assert!(index.pods_of_claim("shop", "data-web-0").is_empty());

        index.update(&key, None);
        assert!(index.pods_on_node("node-b").is_empty());
    }
}
