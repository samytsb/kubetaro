//! Who can talk to whom: what the NetworkPolicies let through from one end to the other, and
//! around one end.
//!
//! - [`Wanted`] is what a question needs of the cluster, [`read`] asks for it, and
//!   [`read_pods`] asks for the network of the Pods each end is judged by
//!   ([`TalkFacts::missing_pods`]). Everything else comes from the Pods the engine watches.
//! - [`answer`] puts it together. It is pure: no request, no clock.
//!
//! # Rules
//!
//! E1 to E12 of `docs/behaviour.md`; here:
//!
//! - **Both halves count.** What goes from one Pod to another must be let out by the policies
//!   of the first and let in by those of the second, on the same port.
//! - **A policy only opens.** The Pods no policy selects for a direction let everything
//!   through; the others let through what one rule of one of their policies says.
//! - **What cannot be told is said.** An answer is held between the ports open for sure and
//!   those that may be: a label that was not read, a range of addresses that holds a Pod, or a
//!   Pod on the network of its Node make the two differ.
//! - **What was not read proves nothing**: a list that is refused or cut leaves its half
//!   unknown, unless the other half is closed by itself.

mod around;
mod cilium;
mod ends;
mod evaluate;
mod policy;
mod ports;
mod read;
#[cfg(test)]
mod tests;

use kd_api::talk::{
    CheckWhat, HalfWhy, Sure, TalkAnswer, TalkAround, TalkBetween, TalkDns, TalkEnd, TalkEnforcer,
    TalkGap, TalkHalf, TalkNow, TalkOther, TalkPass, TalkPort, TalkQuery, TalkWay,
};
use kd_api::{Kind, ObjectKey};

use self::around::Crowd;
use self::ends::{DNS_PORT, Dns, End, dns, resolve};
use self::evaluate::{
    Asked, Judged, Party, Policies, isolated, judge, open_texts, opens_to_anybody, pass, selecting,
};
use crate::model::State;

pub use self::ends::{choices, pods_lists};
pub use self::read::{OtherKinds, TalkFacts, Wanted, read, read_pods};

/// An answer, with what it rests on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answered {
    /// The answer; `None` while an end is not picked.
    pub answer: Option<TalkAnswer>,
    /// What was not read whole and counts for it.
    pub gaps: Vec<TalkGap>,
    /// What applies the policies.
    pub enforcer: Option<TalkEnforcer>,
    /// The app does not know which kinds the cluster serves.
    pub kinds_unknown: bool,
    /// Cilium applies the policies.
    pub cilium: bool,
}

/// The answer to `query`, from what was read and from the Pods the app holds.
pub fn answer(query: &TalkQuery, facts: &TalkFacts, state: &State) -> Answered {
    // Its policies left in a cluster something else took over close nothing.
    let cilium = ends::runs_cilium(state).unwrap_or_else(|| facts.serves_cilium());
    let ask = Ask {
        facts,
        state,
        cilium,
    };
    let answer = match query {
        TalkQuery::Between {
            from: Some(from),
            to: Some(to),
            port,
        } => Some(TalkAnswer::Between(Box::new(ask.between(from, to, *port)))),
        TalkQuery::Around { who: Some(who) } => Some(TalkAnswer::Around(Box::new(ask.around(who)))),
        TalkQuery::Between { .. } | TalkQuery::Around { .. } => None,
    };
    let gaps = answer
        .as_ref()
        .map(|answer| ask.gaps(query, answer))
        .unwrap_or_default();
    Answered {
        answer,
        gaps,
        enforcer: ends::enforcer(state),
        kinds_unknown: facts.kinds_unknown,
        cilium,
    }
}

/// What a question is answered with.
#[derive(Clone, Copy)]
struct Ask<'a> {
    facts: &'a TalkFacts,
    state: &'a State,
    /// Cilium applies the policies.
    cilium: bool,
}

/// What two halves leave together.
struct Both {
    out: Judged,
    into: Judged,
    passes: TalkPass,
    open: Vec<String>,
}

impl Ask<'_> {
    /// The policies that can select `party`.
    fn policies(&self, party: &Party) -> Policies<'_> {
        let namespace = namespace_of(party).unwrap_or_default();
        self.facts.policies(namespace, self.cilium)
    }

    fn both(self, from: &Party, to: &Party, asked: &Asked) -> Both {
        let out = judge(TalkWay::Out, from, to, &self.policies(from), asked);
        let into = judge(TalkWay::In, to, from, &self.policies(to), asked);
        let yes = out.yes.and(&into.yes);
        let passes = pass(&yes, &out.maybe.and(&into.maybe), &asked.ports);
        let open = open_texts(passes, &yes, &asked.ports);
        Both {
            out,
            into,
            passes,
            open,
        }
    }

    fn between(self, from: &TalkEnd, to: &TalkEnd, port: Option<TalkPort>) -> TalkBetween {
        let (facts, state) = (self.facts, self.state);
        let mut from = resolve(from, facts, state, None);
        let apart = shown_pod(&from);
        let mut to = resolve(to, facts, state, apart.as_ref());
        let asked = to.asked(port);
        let pod_port = asked.one.filter(|_| {
            let known = to.forwards.iter().map(|forward| forward.service);
            port.is_some_and(|port| known.clone().any(|service| service == port))
        });
        let (Some(first), Some(second)) = (from.parties.first(), to.parties.first()) else {
            // Without a Pod at one end there is nothing to read the rules against.
            return TalkBetween {
                out: unknown(TalkWay::Out),
                into: unknown(TalkWay::In),
                from: from.side,
                to: to.side,
                pod_port,
                passes: TalkPass::Unknown,
                open: Vec::new(),
                dns: TalkDns::Unknown,
            };
        };
        let shown = self.both(first, second, &asked);
        let is_other = |one: &Both| (one.passes, &one.open) != (shown.passes, &shown.open);
        let senders = from.parties.iter().skip(1);
        from.side.differ = names(senders.filter(|pod| is_other(&self.both(pod, second, &asked))));
        let receivers = to.parties.iter().skip(1);
        to.side.differ = names(receivers.filter(|pod| is_other(&self.both(first, pod, &asked))));
        let mut out = shown.out.half;
        let mut into = shown.into.half;
        out.others = self.others(first, &out);
        into.others = self.others(second, &into);
        TalkBetween {
            dns: self.asks_dns(first),
            from: from.side,
            to: to.side,
            pod_port,
            passes: shown.passes,
            open: shown.open,
            out,
            into,
        }
    }

    fn around(self, who: &TalkEnd) -> TalkAround {
        let end = resolve(who, self.facts, self.state, None);
        let Some(party @ Party::Pod(pod)) = end.parties.first() else {
            return TalkAround {
                who: end.side,
                into: unknown(TalkWay::In),
                out: unknown(TalkWay::Out),
                dns: TalkDns::Unknown,
            };
        };
        let crowd = Crowd::of(self.state, self.facts);
        let policies = self.policies(party);
        let half = |way: TalkWay| {
            let mut half = around::half(way, pod, &policies, &crowd);
            half.others = self.others(party, &half);
            half
        };
        TalkAround {
            into: half(TalkWay::In),
            out: half(TalkWay::Out),
            dns: self.asks_dns(party),
            who: end.side,
        }
    }

    /// The policies of another kind that can change `half`, the one of `party`.
    fn others(self, party: &Party, half: &TalkHalf) -> Vec<TalkOther> {
        let Some(namespace) = namespace_of(party) else {
            return Vec::new();
        };
        let closed = half.passes == TalkPass::Nothing;
        self.facts
            .others
            .iter()
            .filter(|other| other.counts(namespace, half.way, closed))
            .filter_map(|other| match other.found {
                Ok((count, more)) if count > 0 || more => Some(TalkOther {
                    kind: other.kind.clone(),
                    group: other.group.clone(),
                    namespace: other.namespace.clone(),
                    count,
                    more,
                }),
                _ => None,
            })
            .collect()
    }

    /// Whether the policies of `from` let it ask the DNS of the cluster.
    fn asks_dns(self, from: &Party) -> TalkDns {
        let Party::Pod(pod) = from else {
            return TalkDns::Unknown;
        };
        let policies = self.policies(from);
        match dns(self.state) {
            Dns::OnNodes => TalkDns::Unknown,
            Dns::Seen { name, party, port } => {
                let asked = Asked::one(port);
                let half = judge(TalkWay::Out, from, &Party::Pod(party), &policies, &asked).half;
                match half.passes {
                    TalkPass::All | TalkPass::Some => TalkDns::Open,
                    TalkPass::Nothing => TalkDns::Closed { server: Some(name) },
                    TalkPass::Unknown => TalkDns::Unknown,
                }
            }
            Dns::Unseen => {
                if policies.unread.is_some() || policies.cut || pod.host_network {
                    return TalkDns::Unknown;
                }
                let selecting: Vec<_> = selecting(&policies, TalkWay::Out, pod).collect();
                match isolated(&selecting) {
                    // A refusal alone may be about the DNS.
                    Sure::No if selecting.is_empty() => return TalkDns::Open,
                    Sure::No | Sure::Unknown => return TalkDns::Unknown,
                    Sure::Yes => {}
                }
                let may = opens_to_anybody(&policies, pod, DNS_PORT);
                if may {
                    TalkDns::Unknown
                } else {
                    TalkDns::Closed { server: None }
                }
            }
        }
    }

    /// What was not read whole. The labels of a namespace count only when a rule asks for one.
    fn gaps(self, query: &TalkQuery, answer: &TalkAnswer) -> Vec<TalkGap> {
        let halves = match answer {
            TalkAnswer::Between(between) => [&between.out, &between.into],
            TalkAnswer::Around(around) => [&around.into, &around.out],
        };
        let mut rules = halves.iter().flat_map(|half| &half.rules);
        let labels_count = rules.any(|rule| {
            rule.now == Some(TalkNow::Unknown)
                || rule.checks.iter().any(|check| {
                    check.what == CheckWhat::NamespaceLabel && check.passes == Sure::Unknown
                })
        });
        let own: Vec<&str> = query
            .ends()
            .filter_map(|end| match end {
                TalkEnd::Object { key } => key.namespace.as_deref(),
                TalkEnd::Address { .. } => None,
            })
            .collect();
        self.facts.not_whole(&own, labels_count, self.cilium)
    }
}

fn namespace_of(party: &Party) -> Option<&str> {
    match party {
        Party::Pod(pod) => Some(&pod.namespace),
        Party::Address(_) => None,
    }
}

/// A half nothing can be said of.
fn unknown(way: TalkWay) -> TalkHalf {
    TalkHalf {
        way,
        passes: TalkPass::Unknown,
        why: HalfWhy::Rules,
        open: Vec::new(),
        policies: Vec::new(),
        rules: Vec::new(),
        more_rules: 0,
        filters: false,
        invalid: Vec::new(),
        others: Vec::new(),
    }
}

/// The Pod an end is judged by.
fn shown_pod(end: &End) -> Option<ObjectKey> {
    let Some(Party::Pod(pod)) = end.parties.first() else {
        return None;
    };
    let name = pod.name.as_ref()?;
    Some(ObjectKey::namespaced(Kind::Pod, &pod.namespace, name))
}

fn names<'p>(parties: impl Iterator<Item = &'p Party>) -> Vec<String> {
    parties
        .filter_map(|party| match party {
            Party::Pod(pod) => pod.name.as_deref().map(policy::clean),
            Party::Address(_) => None,
        })
        .collect()
}
