//! What the NetworkPolicies of one end let through towards the other. Pure.
//!
//! Every answer is held between two sets of ports: those open for sure, and those that may
//! be. What the app cannot tell (a label it did not read, a range that holds the address of a
//! Pod, a Pod on the network of its Node) makes the two differ, and never picks one.

use std::collections::BTreeMap;
use std::net::IpAddr;

use kd_api::resources::cert_manager::ChainRead;
use kd_api::talk::{
    CheckHint, CheckWhat, HalfWhy, Sure, TALK_MAX_RULES, TalkCheck, TalkHalf, TalkPass, TalkPeer,
    TalkPort, TalkProtocol, TalkRule, TalkWay,
};

use super::policy::{Block, NAMESPACE_NAME, Peer, Policy, PortRef, PortRule, Rule, clean};
use super::ports::PortSet;
use crate::kinds::Selector;

/// One end of a question, as the rules see it.
#[derive(Debug, Clone, PartialEq)]
pub enum Party {
    /// A Pod.
    Pod(PodParty),
    /// An address outside of the cluster.
    Address(IpAddr),
}

/// A Pod, or the one a template would make.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PodParty {
    /// Its name; `None`: it is not made yet.
    pub name: Option<String>,
    /// Its namespace.
    pub namespace: String,
    /// Its labels.
    pub labels: BTreeMap<String, String>,
    /// The labels of its namespace; `None`: they are not read.
    pub namespace_labels: Option<BTreeMap<String, String>>,
    /// The ports it declares.
    pub ports: Vec<Declared>,
    /// It is on the network of its Node.
    pub host_network: bool,
    /// Its addresses; empty: not known.
    pub addresses: Vec<IpAddr>,
    /// Its Node.
    pub node: Option<String>,
    /// The addresses of its Node; empty: not known.
    pub node_addresses: Vec<IpAddr>,
}

/// A port a container declares.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Declared {
    /// Its name.
    pub name: Option<String>,
    /// Its number and protocol.
    pub port: TalkPort,
}

impl Declared {
    /// `http 8080/TCP`.
    fn text(&self) -> String {
        match &self.name {
            Some(name) => format!("{name} {}", self.port),
            None => self.port.to_string(),
        }
    }
}

/// A port of a Service, and the one of the Pod behind it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Forward {
    pub(super) service: TalkPort,
    pub(super) pod: u16,
}

/// What is asked of the ports.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Asked {
    /// The ports of the Pod the question is about.
    pub(super) ports: PortSet,
    /// The question is about one port.
    pub(super) one: Option<TalkPort>,
    /// Where the Service between them sends, when there is one.
    pub(super) forwards: Vec<Forward>,
}

impl Asked {
    /// Every port.
    pub(super) fn all() -> Asked {
        Asked {
            ports: PortSet::all(),
            one: None,
            forwards: Vec::new(),
        }
    }

    /// One port.
    pub(super) fn one(port: TalkPort) -> Asked {
        Asked {
            ports: PortSet::one(port),
            one: Some(port),
            forwards: Vec::new(),
        }
    }
}

/// The policies of a namespace, as read.
#[derive(Debug, Clone, PartialEq)]
pub struct Policies {
    /// The policies.
    pub list: Vec<Policy>,
    /// The namespace holds more of them.
    pub cut: bool,
}

/// One half, with the sets it is held between.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Judged {
    pub(super) half: TalkHalf,
    pub(super) yes: PortSet,
    pub(super) maybe: PortSet,
}

/// Ports open for sure, and ports that may be.
#[derive(Debug, Clone, PartialEq)]
struct Between {
    yes: PortSet,
    maybe: PortSet,
}

impl Between {
    fn sure(ports: PortSet) -> Between {
        Between {
            yes: ports.clone(),
            maybe: ports,
        }
    }
}

/// What passes of the ports asked for, between those open for sure and those that may be.
pub(super) fn pass(yes: &PortSet, maybe: &PortSet, asked: &PortSet) -> TalkPass {
    if yes.holds(asked) {
        TalkPass::All
    } else if maybe.and(asked).is_empty() {
        TalkPass::Nothing
    } else if yes.and(asked).is_empty() {
        TalkPass::Unknown
    } else {
        TalkPass::Some
    }
}

/// The ports open for sure in words, when they are only some.
pub(super) fn open_texts(passes: TalkPass, yes: &PortSet, asked: &PortSet) -> Vec<String> {
    match passes {
        TalkPass::Some => yes.and(asked).texts(),
        TalkPass::All | TalkPass::Nothing | TalkPass::Unknown => Vec::new(),
    }
}

/// What the policies of `me` say of `other`: what goes out to it, or what comes in from it.
/// `policies` are those of the namespace of `me`.
pub(super) fn judge(
    way: TalkWay,
    me: &Party,
    other: &Party,
    policies: Result<&Policies, &ChainRead>,
    asked: &Asked,
) -> Judged {
    let whole = |why: HalfWhy| {
        close(
            way,
            why,
            Between::sure(PortSet::all()),
            Vec::new(),
            &asked.ports,
        )
    };
    let Party::Pod(pod) = me else {
        return whole(HalfWhy::Address);
    };
    if is_same_pod(pod, other) {
        return whole(HalfWhy::Itself);
    }
    if let Party::Address(address) = other
        && pod.node_addresses.contains(address)
    {
        return whole(HalfWhy::ItsNode);
    }
    let policies = match policies {
        Ok(policies) => policies,
        Err(read) => {
            let read = read.clone();
            let unknown = Between {
                yes: PortSet::none(),
                maybe: PortSet::all(),
            };
            return close(
                way,
                HalfWhy::Unread { read },
                unknown,
                Vec::new(),
                &asked.ports,
            );
        }
    };
    let selecting: Vec<(&Policy, &[Rule])> = selecting(policies, way, pod).collect();
    if selecting.is_empty() {
        let mut open = Between::sure(PortSet::all());
        if policies.cut {
            open.yes = PortSet::none();
        }
        return close(way, HalfWhy::NoPolicy, open, Vec::new(), &asked.ports);
    }
    // A named port is one of the Pod that is reached.
    let target = match way {
        TalkWay::In => me,
        TalkWay::Out => other,
    };
    let mut open = Between::sure(PortSet::none());
    let mut rules = Vec::new();
    for (policy, entries) in &selecting {
        if entries.is_empty() {
            rules.push(nobody(policy));
        }
        for rule in *entries {
            let ports = opened(rule, target);
            for peer in &rule.peers {
                let (passes, mut checks) = check_peer(peer, policy.namespace(), other);
                if passes == Sure::Yes {
                    open.yes = open.yes.or(&ports.yes);
                }
                if passes != Sure::No {
                    open.maybe = open.maybe.or(&ports.maybe);
                }
                checks.extend(check_ports(rule, &ports, target, asked));
                rules.push(row(
                    policy,
                    peer,
                    rule,
                    passes.min(reaches(&ports, asked)),
                    checks,
                ));
            }
        }
    }
    let mut why = HalfWhy::Rules;
    if policies.cut {
        open.maybe = PortSet::all();
    }
    if !open.yes.holds(&asked.ports) {
        if pod.host_network {
            why = HalfWhy::HostNetwork;
            open.maybe = PortSet::all();
        } else if is_on_node_of(other, pod) {
            why = HalfWhy::ItsNode;
            open.maybe = PortSet::all();
        }
    }
    let mut judged = close(way, why, open, rules, &asked.ports);
    judged.half.policies = selecting
        .iter()
        .map(|(policy, _)| policy.key.clone())
        .collect();
    judged
}

/// The policies that select `pod` for `way`, with their rules.
pub(super) fn selecting<'p>(
    policies: &'p Policies,
    way: TalkWay,
    pod: &'p PodParty,
) -> impl Iterator<Item = (&'p Policy, &'p [Rule])> {
    policies.list.iter().filter_map(move |policy| {
        let rules = policy.rules(way)?;
        let label = |key: &str| pod.labels.get(key).map(String::as_str);
        policy.selects.matches(label).then_some((policy, rules))
    })
}

/// Whether some rule for `way` lets out to anybody on `asked`.
pub(super) fn opens_to_anybody(policies: &Policies, pod: &PodParty, asked: TalkPort) -> bool {
    let asked = PortSet::one(asked);
    selecting(policies, TalkWay::Out, pod).any(|(_, rules)| {
        rules.iter().any(|rule| {
            // A name cannot be told without the Pod that has it.
            let named = rule
                .ports
                .iter()
                .any(|port| matches!(port.port, PortRef::Named(_)));
            named
                || !opened(rule, &Party::Address([0, 0, 0, 0].into()))
                    .maybe
                    .and(&asked)
                    .is_empty()
        })
    })
}

fn is_same_pod(pod: &PodParty, other: &Party) -> bool {
    match other {
        Party::Pod(other) => {
            pod.name.is_some() && pod.name == other.name && pod.namespace == other.namespace
        }
        Party::Address(_) => false,
    }
}

/// Whether `other` is on the network of the Node of `pod`.
fn is_on_node_of(other: &Party, pod: &PodParty) -> bool {
    match other {
        Party::Pod(other) => other.host_network && other.node.is_some() && other.node == pod.node,
        Party::Address(_) => false,
    }
}

fn close(
    way: TalkWay,
    why: HalfWhy,
    open: Between,
    mut rules: Vec<TalkRule>,
    asked: &PortSet,
) -> Judged {
    rules.sort_by_key(rank);
    let more_rules = rules.len().saturating_sub(TALK_MAX_RULES);
    rules.truncate(TALK_MAX_RULES);
    let passes = pass(&open.yes, &open.maybe, asked);
    Judged {
        half: TalkHalf {
            way,
            passes,
            why,
            open: open_texts(passes, &open.yes, asked),
            policies: Vec::new(),
            rules,
            more_rules: u32::try_from(more_rules).unwrap_or(u32::MAX),
            others: Vec::new(),
        },
        yes: open.yes,
        maybe: open.maybe,
    }
}

/// The rules that let through, then those that may, then the nearest ones.
fn rank(rule: &TalkRule) -> (u8, usize) {
    let missing = rule.checks.iter().filter(|check| check.passes == Sure::No);
    match (rule.passes, &rule.peer) {
        (Sure::Yes, _) => (0, 0),
        (Sure::Unknown, _) => (1, 0),
        (Sure::No, TalkPeer::Nobody) => (3, 0),
        (Sure::No, _) => (2, missing.count()),
    }
}

/// The line of a policy without a rule.
pub(super) fn nobody(policy: &Policy) -> TalkRule {
    TalkRule {
        policy: policy.key.clone(),
        peer: TalkPeer::Nobody,
        ports: Vec::new(),
        passes: Sure::No,
        near: false,
        checks: Vec::new(),
        now: None,
    }
}

/// The line of one entry of a rule.
pub(super) fn row(
    policy: &Policy,
    peer: &Peer,
    rule: &Rule,
    passes: Sure,
    checks: Vec<TalkCheck>,
) -> TalkRule {
    let missing = checks.iter().filter(|check| check.passes != Sure::Yes);
    TalkRule {
        policy: policy.key.clone(),
        peer: peer.words(policy.namespace()),
        ports: rule.ports.iter().map(|port| port.text.clone()).collect(),
        passes,
        near: passes == Sure::No && missing.count() == 1,
        checks,
        now: None,
    }
}

// ------------------------------------------------------------------ whom a rule lets through

/// Whether `peer`, of a policy of `namespace`, is `other`; and line by line.
pub(super) fn check_peer(peer: &Peer, namespace: &str, other: &Party) -> (Sure, Vec<TalkCheck>) {
    match (peer, other) {
        (Peer::Everybody, _) => (Sure::Yes, Vec::new()),
        (Peer::Unreadable, _) => (Sure::Unknown, Vec::new()),
        (Peer::Block(block), Party::Address(address)) => {
            let passes = Sure::from(block.holds(*address));
            let check = block_check(block, address.to_string(), passes, None);
            (passes, vec![check])
        }
        (Peer::Block(block), Party::Pod(pod)) => {
            let held = pod.addresses.iter().any(|address| block.holds(*address));
            let (passes, hint) = if pod.host_network && held {
                (Sure::Unknown, Some(CheckHint::HostNetwork))
            } else if held || pod.addresses.is_empty() {
                (Sure::Unknown, Some(CheckHint::BlockOfPods))
            } else {
                (Sure::No, None)
            };
            let found: Vec<String> = pod.addresses.iter().map(IpAddr::to_string).collect();
            let check = block_check(block, found.join(", "), passes, hint);
            (passes, vec![check])
        }
        (Peer::Pods { labels, .. }, Party::Address(address)) => {
            let check = TalkCheck {
                what: CheckWhat::Pods,
                wanted: labels
                    .as_ref()
                    .map(|labels| clean(&labels.display()))
                    .unwrap_or_default(),
                found: Some(address.to_string()),
                passes: Sure::No,
                hint: None,
            };
            (Sure::No, vec![check])
        }
        (Peer::Pods { labels, namespaces }, Party::Pod(pod)) => {
            let mut checks = check_namespace(namespaces.as_ref(), namespace, pod);
            for (key, term) in labels.iter().flat_map(Selector::terms) {
                let value = pod.labels.get(key).map(String::as_str);
                checks.push(TalkCheck {
                    what: CheckWhat::Label,
                    wanted: clean(&term.display()),
                    found: value.map(|value| label_text(key, value)),
                    passes: term.matches(|_| value).into(),
                    hint: None,
                });
            }
            let mut passes = least(&checks);
            // The rules see it as a Pod or as its Node: it depends on the plugin.
            if pod.host_network && passes == Sure::Yes {
                passes = Sure::Unknown;
                checks.push(TalkCheck {
                    what: CheckWhat::Pods,
                    wanted: String::new(),
                    found: None,
                    passes,
                    hint: Some(CheckHint::HostNetwork),
                });
            }
            (passes, checks)
        }
    }
}

/// The lines about the namespace of `pod`, for a policy of `own`.
fn check_namespace(namespaces: Option<&Selector>, own: &str, pod: &PodParty) -> Vec<TalkCheck> {
    let Some(selector) = namespaces else {
        let same = pod.namespace == own;
        return vec![TalkCheck {
            what: CheckWhat::Namespace,
            wanted: clean(own),
            found: Some(clean(&pod.namespace)),
            passes: same.into(),
            hint: (!same).then_some(CheckHint::OwnNamespaceOnly),
        }];
    };
    selector
        .terms()
        .into_iter()
        .map(|(key, term)| {
            if key == NAMESPACE_NAME {
                let name = term.only_value(NAMESPACE_NAME).map(clean);
                return TalkCheck {
                    what: CheckWhat::Namespace,
                    wanted: name.unwrap_or_else(|| clean(&term.display())),
                    found: Some(clean(&pod.namespace)),
                    passes: term.matches(|_| Some(&pod.namespace)).into(),
                    hint: None,
                };
            }
            let labels = pod.namespace_labels.as_ref();
            let value = labels
                .and_then(|labels| labels.get(key))
                .map(String::as_str);
            TalkCheck {
                what: CheckWhat::NamespaceLabel,
                wanted: clean(&term.display()),
                found: value.map(|value| label_text(key, value)),
                passes: match labels {
                    Some(_) => term.matches(|_| value).into(),
                    None => Sure::Unknown,
                },
                hint: None,
            }
        })
        .collect()
}

fn block_check(block: &Block, found: String, passes: Sure, hint: Option<CheckHint>) -> TalkCheck {
    TalkCheck {
        what: CheckWhat::Address,
        wanted: clean(&block.cidr.text),
        found: (!found.is_empty()).then_some(found),
        passes,
        hint,
    }
}

fn label_text(key: &str, value: &str) -> String {
    clean(&format!("{key}={value}"))
}

/// The answer of lines that must all fit.
fn least(checks: &[TalkCheck]) -> Sure {
    checks
        .iter()
        .map(|check| check.passes)
        .min()
        .unwrap_or(Sure::Yes)
}

// ------------------------------------------------------------------ the ports of a rule

/// The ports `rule` opens on `target`.
fn opened(rule: &Rule, target: &Party) -> Between {
    if rule.ports.is_empty() {
        return Between::sure(PortSet::all());
    }
    let mut open = Between::sure(PortSet::none());
    for port in &rule.ports {
        let one = resolve(port, target);
        open.yes = open.yes.or(&one.yes);
        open.maybe = open.maybe.or(&one.maybe);
    }
    open
}

fn resolve(entry: &PortRule, target: &Party) -> Between {
    let unknown = Between {
        yes: PortSet::none(),
        maybe: PortSet::all(),
    };
    let Some(protocol) = entry.protocol else {
        // Not one of the three protocols a question is about.
        return Between::sure(PortSet::none());
    };
    match &entry.port {
        PortRef::All => Between::sure(PortSet::all_of(protocol)),
        PortRef::Range(first, last) => Between::sure(PortSet::range(*first, *last, protocol)),
        PortRef::Unreadable => unknown,
        PortRef::Named(name) => {
            let mut ports = PortSet::none();
            for declared in named(name, protocol, target) {
                ports = ports.or(&PortSet::one(declared.port));
            }
            Between::sure(ports)
        }
    }
}

/// The ports of `target` with this name and this protocol. An address has none.
fn named<'t>(
    name: &'t str,
    protocol: TalkProtocol,
    target: &'t Party,
) -> impl Iterator<Item = &'t Declared> {
    declared(target).iter().filter(move |declared| {
        declared.name.as_deref() == Some(name) && declared.port.protocol == protocol
    })
}

fn declared(target: &Party) -> &[Declared] {
    match target {
        Party::Pod(pod) => &pod.ports,
        Party::Address(_) => &[],
    }
}

/// Whether some port asked for is open.
fn reaches(ports: &Between, asked: &Asked) -> Sure {
    if !ports.yes.and(&asked.ports).is_empty() {
        Sure::Yes
    } else if !ports.maybe.and(&asked.ports).is_empty() {
        Sure::Unknown
    } else {
        Sure::No
    }
}

/// The line about the ports; none when the rule opens them all.
fn check_ports(rule: &Rule, ports: &Between, target: &Party, asked: &Asked) -> Option<TalkCheck> {
    if rule.ports.is_empty() {
        return None;
    }
    let texts = |list: &mut dyn Iterator<Item = &Declared>| {
        let texts: Vec<String> = list.map(Declared::text).collect();
        (!texts.is_empty()).then(|| texts.join(", "))
    };
    let passes = reaches(ports, asked);
    let mut open = declared(target)
        .iter()
        .filter(|declared| ports.maybe.holds(&PortSet::one(declared.port)));
    let fitting = texts(&mut open);
    let no_such_name = rule
        .ports
        .iter()
        .any(|entry| match (&entry.port, entry.protocol) {
            (PortRef::Named(name), Some(protocol)) => {
                named(name, protocol, target).next().is_none()
            }
            _ => false,
        });
    let of_service = asked.forwards.iter().find(|forward| {
        forward.service.number != forward.pod && ports.yes.holds(&PortSet::one(forward.service))
    });
    let (found, hint) = match (asked.one, fitting) {
        (Some(port), _) if passes != Sure::No => (Some(port.to_string()), None),
        (None, Some(fitting)) if passes != Sure::No => (Some(fitting), None),
        (None, None) if passes != Sure::No => (None, Some(CheckHint::NotDeclared)),
        (one, _) => {
            let hint = match of_service {
                Some(forward) => Some(CheckHint::ServicePort {
                    service: forward.service.number,
                    pod: forward.pod,
                }),
                None if no_such_name => Some(CheckHint::NoSuchName),
                None => None,
            };
            let all = texts(&mut declared(target).iter());
            (one.map(|port| port.to_string()).or(all), hint)
        }
    };
    let wanted: Vec<&str> = rule.ports.iter().map(|port| port.text.as_str()).collect();
    Some(TalkCheck {
        what: CheckWhat::Port,
        wanted: wanted.join(", "),
        found,
        passes,
        hint,
    })
}
