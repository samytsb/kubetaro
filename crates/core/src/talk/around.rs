//! Who may come in, and where one end may go: every rule of its policies, and the Pods each
//! one lets through now. Pure.

use std::collections::{BTreeMap, BTreeSet};

use kd_api::Kind;
use kd_api::talk::{
    HalfWhy, Sure, TALK_MAX_NAMES, TALK_MAX_RULES, TalkHalf, TalkNow, TalkPass, TalkPeer, TalkRule,
    TalkWay,
};

use super::ends::{as_party, workload_of};
use super::evaluate::{
    Party, PodParty, Policies, Selecting, View, check_peer, isolated, keys, nobody, row, selecting,
};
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
            pods.push((
                Party::Pod(Box::new(as_party(pod, own.clone()))),
                clean(&name),
            ));
        }
        Crowd {
            pods,
            whole: state.freshness_for(Kind::Pod, None).is_live(),
            held,
        }
    }

    /// The Pods `peer`, of a policy of `namespace`, is about.
    fn behind(&self, peer: &Peer, namespace: &str, view: View<'_>) -> Option<TalkNow> {
        match peer {
            Peer::Block(_) | Peer::Names(_) => return Some(TalkNow::Outside),
            Peer::Pods { .. } => {}
            _ => return None,
        }
        let mut names: BTreeSet<&str> = BTreeSet::new();
        let mut pods = 0_u32;
        for (party, name) in &self.pods {
            match check_peer(peer, namespace, party, view).0 {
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
    policies: &Policies<'_>,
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
        filters: false,
        invalid: policies.invalid.clone(),
        others: Vec::new(),
    };
    if policies.cilium && pod.host_network {
        let passes = if policies.for_nodes || policies.unread.is_some() {
            TalkPass::Unknown
        } else {
            TalkPass::All
        };
        return empty(passes, HalfWhy::HostNetwork);
    }
    let view = View {
        cilium: policies.cilium,
        me: pod,
        service: None,
    };
    let selecting: Vec<Selecting<'_>> = selecting(policies, way, pod).collect();
    let mut denied: Vec<TalkRule> = Vec::new();
    let mut open: Vec<TalkRule> = Vec::new();
    let mut closed: Vec<TalkRule> = Vec::new();
    for one in &selecting {
        if one.section.rules.is_empty() {
            closed.push(nobody(one.policy));
        }
        for rule in &one.section.rules {
            for peer in &rule.peers {
                let mut row = row(one.policy, peer, rule, Sure::Yes, Vec::new());
                row.now = crowd.behind(peer, one.policy.namespace(), view);
                if *peer == Peer::Nobody {
                    row.passes = Sure::No;
                    closed.push(row);
                } else if rule.denies {
                    denied.push(row);
                } else {
                    open.push(row);
                }
            }
        }
    }
    let isolated = isolated(&selecting);
    let everything = |rule: &TalkRule| {
        let is_everybody = match &rule.peer {
            TalkPeer::Everybody => true,
            TalkPeer::Entities { names } => names.iter().any(|name| name == "all"),
            _ => false,
        };
        is_everybody && rule.ports.is_empty() && !rule.filters
    };
    let is_open = isolated == Sure::No || open.iter().any(everything);
    let is_unsure = policies.cut || isolated == Sure::Unknown;
    let (passes, why) = if let Some(read) = &policies.unread {
        (TalkPass::Unknown, HalfWhy::Unread { read: read.clone() })
    } else if selecting.is_empty() && policies.cut {
        (TalkPass::Unknown, HalfWhy::NoPolicy)
    } else if selecting.is_empty() {
        (TalkPass::All, HalfWhy::NoPolicy)
    } else if is_open && denied.is_empty() {
        (TalkPass::All, HalfWhy::Rules)
    } else if pod.host_network {
        (TalkPass::Unknown, HalfWhy::HostNetwork)
    } else if is_open || !open.is_empty() {
        (TalkPass::Some, HalfWhy::Rules)
    } else if is_unsure {
        (TalkPass::Unknown, HalfWhy::Rules)
    } else {
        (TalkPass::Nothing, HalfWhy::Rules)
    };
    let mut rules = denied;
    rules.extend(open);
    rules.extend(closed);
    let more_rules = rules.len().saturating_sub(TALK_MAX_RULES);
    rules.truncate(TALK_MAX_RULES);
    TalkHalf {
        policies: keys(&selecting),
        rules,
        more_rules: u32::try_from(more_rules).unwrap_or(u32::MAX),
        ..empty(passes, why)
    }
}
