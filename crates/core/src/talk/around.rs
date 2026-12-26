//! Who may come in, and where one end may go: every rule of its policies, and the Pods each
//! one lets through now. Pure.

use std::collections::{BTreeMap, BTreeSet};

use kd_api::resources::cert_manager::ChainRead;
use kd_api::talk::{
    HalfWhy, Sure, TALK_MAX_NAMES, TALK_MAX_RULES, TalkHalf, TalkNow, TalkPass, TalkPeer, TalkRule,
    TalkWay,
};
use kd_api::{Kind, ObjectKey};

use super::ends::{as_party, workload_of};
use super::evaluate::{Party, PodParty, Policies, check_peer, nobody, row, selecting};
use super::policy::{Peer, clean};
use super::read::TalkFacts;
use crate::model::State;

/// The Pods a rule can let through: those the app holds that have a network.
pub(super) struct Crowd {
    pods: Vec<(Party, String)>,
    /// They are all the Pods of the cluster.
    whole: bool,
    /// The namespaces whose Pods are all held.
    held: BTreeSet<String>,
}

impl Crowd {
    pub(super) fn of(state: &State, facts: &TalkFacts) -> Crowd {
        let mut labels: BTreeMap<&str, Option<BTreeMap<String, String>>> = BTreeMap::new();
        let mut held = BTreeSet::new();
        let mut pods = Vec::new();
        for (key, pod) in &state.pods {
            let namespace = key.namespace.as_deref().unwrap_or_default();
            let own = labels.entry(namespace).or_insert_with(|| {
                if state.freshness_for(Kind::Pod, Some(namespace)).is_live() {
                    held.insert(namespace.to_string());
                }
                facts.namespace_labels(namespace)
            });
            if pod.has_ended() {
                continue;
            }
            let name = workload_of(pod).map_or_else(|| key.name.clone(), |workload| workload.name);
            pods.push((Party::Pod(as_party(pod, own.clone())), clean(&name)));
        }
        Crowd {
            pods,
            whole: state.freshness_for(Kind::Pod, None).is_live(),
            held,
        }
    }

    /// The Pods `peer`, of a policy of `namespace`, lets through.
    fn behind(&self, peer: &Peer, namespace: &str) -> Option<TalkNow> {
        match peer {
            Peer::Everybody | Peer::Unreadable => return None,
            Peer::Block(_) => return Some(TalkNow::Outside),
            Peer::Pods { .. } => {}
        }
        let mut names: BTreeSet<&str> = BTreeSet::new();
        let mut pods = 0_u32;
        for (party, name) in &self.pods {
            match check_peer(peer, namespace, party).0 {
                Sure::Yes => {
                    names.insert(name);
                    pods = pods.saturating_add(1);
                }
                // The labels of its namespace are not read: a count would be a guess.
                Sure::Unknown => return Some(TalkNow::Unknown),
                Sure::No => {}
            }
        }
        if !self.sees(peer, namespace) {
            return Some(TalkNow::Unknown);
        }
        let more = names.len().saturating_sub(TALK_MAX_NAMES);
        Some(TalkNow::Pods {
            names: names
                .into_iter()
                .take(TALK_MAX_NAMES)
                .map(str::to_string)
                .collect(),
            more: u32::try_from(more).unwrap_or(u32::MAX),
            pods,
        })
    }

    /// Whether all the Pods `peer` can mean are held.
    fn sees(&self, peer: &Peer, namespace: &str) -> bool {
        use kd_api::talk::TalkNamespaces::{Named, Own};
        self.whole
            || matches!(
                peer.words(namespace),
                TalkPeer::Pods { namespaces: Own { name } | Named { name }, .. }
                    if self.held.contains(&name)
            )
    }
}

/// What the policies of `pod` let in or out, whoever is at the other end.
pub(super) fn half(
    way: TalkWay,
    pod: &PodParty,
    policies: Result<&Policies, &ChainRead>,
    crowd: &Crowd,
) -> TalkHalf {
    let empty = |passes: TalkPass, why: HalfWhy| TalkHalf {
        way,
        passes,
        why,
        open: Vec::new(),
        policies: Vec::new(),
        rules: Vec::new(),
        more_rules: 0,
        others: Vec::new(),
    };
    let policies = match policies {
        Ok(policies) => policies,
        Err(read) => {
            let read = read.clone();
            return empty(TalkPass::Unknown, HalfWhy::Unread { read });
        }
    };
    let mut keys: Vec<ObjectKey> = Vec::new();
    let mut open: Vec<TalkRule> = Vec::new();
    let mut closed: Vec<TalkRule> = Vec::new();
    for (policy, rules) in selecting(policies, way, pod) {
        keys.push(policy.key.clone());
        if rules.is_empty() {
            closed.push(nobody(policy));
        }
        for rule in rules {
            for peer in &rule.peers {
                let mut row = row(policy, peer, rule, Sure::Yes, Vec::new());
                row.now = crowd.behind(peer, policy.namespace());
                open.push(row);
            }
        }
    }
    if keys.is_empty() {
        let passes = if policies.cut {
            TalkPass::Unknown
        } else {
            TalkPass::All
        };
        return empty(passes, HalfWhy::NoPolicy);
    }
    let everything = |rule: &TalkRule| rule.peer == TalkPeer::Everybody && rule.ports.is_empty();
    let (passes, why) = if open.iter().any(everything) {
        (TalkPass::All, HalfWhy::Rules)
    } else if pod.host_network {
        (TalkPass::Unknown, HalfWhy::HostNetwork)
    } else if !open.is_empty() {
        (TalkPass::Some, HalfWhy::Rules)
    } else if policies.cut {
        (TalkPass::Unknown, HalfWhy::Rules)
    } else {
        (TalkPass::Nothing, HalfWhy::Rules)
    };
    open.extend(closed);
    let more_rules = open.len().saturating_sub(TALK_MAX_RULES);
    open.truncate(TALK_MAX_RULES);
    TalkHalf {
        policies: keys,
        rules: open,
        more_rules: u32::try_from(more_rules).unwrap_or(u32::MAX),
        ..empty(passes, why)
    }
}
