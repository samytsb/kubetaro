//! What the NetworkPolicies of one end let through towards the other. Pure.
//!
//! Every answer is held between two sets of ports: those open for sure, and those that may
//! be. What the app cannot tell (a label it did not read, a range that holds the address of a
//! Pod, a Pod on the network of its Node) makes the two differ, and never picks one.

use std::collections::BTreeMap;
use std::net::IpAddr;

use kd_api::ObjectKey;
use kd_api::resources::cert_manager::ChainRead;
use kd_api::talk::{
    CheckHint, CheckWhat, HalfWhy, Sure, TALK_MAX_RULES, TalkCheck, TalkHalf, TalkPass, TalkPeer,
    TalkPort, TalkProtocol, TalkRule, TalkWay,
};

use super::cilium::{CLUSTER, SERVICE_ACCOUNT, is_ignored};
use super::policy::{
    Block, NAMESPACE_NAME, Peer, Policy, PortRef, PortRule, Rule, Section, clean, service_text,
};
use super::ports::PortSet;
use crate::kinds::Selector;

/// One end of a question, as the rules see it.
#[derive(Debug, Clone, PartialEq)]
pub enum Party {
    /// A Pod.
    Pod(Box<PodParty>),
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
    /// Its ServiceAccount.
    pub service_account: Option<String>,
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
    /// That Service.
    pub(super) service: Option<ObjectKey>,
}

impl Asked {
    /// Every port.
    pub(super) fn all() -> Asked {
        Asked {
            ports: PortSet::all(),
            one: None,
            forwards: Vec::new(),
            service: None,
        }
    }

    /// One port.
    pub(super) fn one(port: TalkPort) -> Asked {
        Asked {
            ports: PortSet::one(port),
            one: Some(port),
            forwards: Vec::new(),
            service: None,
        }
    }
}

/// The policies that can select the Pods of a namespace, and how they are applied.
#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct Policies<'a> {
    pub(super) list: Vec<&'a Policy>,
    /// The namespace holds more NetworkPolicies.
    pub(super) cut: bool,
    /// Some of them could not be read: they may open as well as close.
    pub(super) unread: Option<ChainRead>,
    /// Cilium applies them.
    pub(super) cilium: bool,
    /// Some are for the Nodes themselves (Cilium).
    pub(super) for_nodes: bool,
    /// Those Cilium refused.
    pub(super) invalid: Vec<ObjectKey>,
}

/// How the rules of one Pod see the other end.
#[derive(Debug, Clone, Copy)]
pub(super) struct View<'a> {
    /// Cilium applies them.
    pub(super) cilium: bool,
    /// The Pod whose rules they are.
    pub(super) me: &'a PodParty,
    /// The Service that leads to the other end.
    pub(super) service: Option<&'a ObjectKey>,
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

    /// Adds the ports of a rule that is about the other end as `sure` says.
    fn add(&mut self, ports: &Between, sure: Sure) {
        if sure == Sure::Yes {
            self.yes = self.yes.or(&ports.yes);
        }
        if sure != Sure::No {
            self.maybe = self.maybe.or(&ports.maybe);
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
/// `policies` are those that can select `me`.
pub(super) fn judge(
    way: TalkWay,
    me: &Party,
    other: &Party,
    policies: &Policies<'_>,
    asked: &Asked,
) -> Judged {
    let without_rules = |why: HalfWhy, open: Between| close(way, why, open, Vec::new(), asked);
    let whole = |why: HalfWhy| without_rules(why, Between::sure(PortSet::all()));
    let Party::Pod(pod) = me else {
        return whole(HalfWhy::Address);
    };
    if is_same_pod(pod, other) {
        return whole(HalfWhy::Itself);
    }
    let view = View {
        cilium: policies.cilium,
        me: pod,
        service: asked.service.as_ref().filter(|_| way == TalkWay::Out),
    };
    if is_always_open(way, view, other) {
        return whole(HalfWhy::ItsNode);
    }
    if view.cilium && pod.host_network {
        // Cilium does not know it as a Pod: only a policy for the Nodes can close it.
        let mut open = Between::sure(PortSet::all());
        if policies.for_nodes || policies.unread.is_some() {
            open.yes = PortSet::none();
        }
        return without_rules(HalfWhy::HostNetwork, open);
    }
    // A named port is one of the Pod that is reached.
    let target = match way {
        TalkWay::In => me,
        TalkWay::Out => other,
    };
    let selecting: Vec<Selecting<'_>> = selecting(policies, way, pod).collect();
    let mut opened_ports = Between::sure(PortSet::none());
    let mut denied = Between::sure(PortSet::none());
    // What is open without a look into the requests.
    let mut plain = PortSet::none();
    let mut rules = Vec::new();
    for Selecting {
        policy,
        section,
        sure,
    } in &selecting
    {
        if section.rules.is_empty() {
            rules.push(nobody(policy));
        }
        for rule in &section.rules {
            let ports = opened(rule, target);
            for peer in &rule.peers {
                let (passes, mut checks) = check_peer(peer, policy.namespace(), other, view);
                let counts = passes.min(*sure);
                if rule.denies {
                    denied.add(&ports, counts);
                } else {
                    opened_ports.add(&ports, counts);
                    if counts == Sure::Yes && !rule.filters {
                        plain = plain.or(&ports.yes);
                    }
                }
                checks.extend(check_ports(rule, &ports, target, asked));
                rules.push(row(
                    policy,
                    peer,
                    rule,
                    counts.min(reaches(&ports, asked)),
                    checks,
                ));
            }
        }
    }
    let isolated = isolated(&selecting);
    if isolated == Sure::No {
        opened_ports = Between::sure(PortSet::all());
        plain = PortSet::all();
        if policies.cut {
            opened_ports.yes = PortSet::none();
        }
    } else if isolated == Sure::Unknown || policies.cut {
        opened_ports.maybe = PortSet::all();
    }
    let mut open = Between {
        yes: opened_ports.yes.minus(&denied.maybe),
        maybe: opened_ports.maybe.minus(&denied.yes),
    };
    let mut why = if isolated == Sure::No && rules.is_empty() {
        HalfWhy::NoPolicy
    } else {
        HalfWhy::Rules
    };
    if !view.cilium && !open.yes.holds(&asked.ports) {
        if pod.host_network {
            why = HalfWhy::HostNetwork;
            open.maybe = PortSet::all();
        } else if is_on_my_node(view.me, other) == Sure::Yes {
            why = HalfWhy::ItsNode;
            open.maybe = PortSet::all();
        }
    }
    if let Some(read) = &policies.unread {
        open = Between {
            yes: PortSet::none(),
            // Nothing that was not read opens what a rule refuses.
            maybe: PortSet::all().minus(&denied.yes),
        };
        if !open.maybe.and(&asked.ports).is_empty() {
            why = HalfWhy::Unread { read: read.clone() };
        }
    }
    let passing = open.yes.and(&asked.ports);
    let filters = !passing.is_empty() && !plain.holds(&passing);
    let mut judged = close(way, why, open, rules, asked);
    judged.half.filters = filters;
    judged.half.policies = keys(&selecting);
    judged.half.invalid.clone_from(&policies.invalid);
    judged
}

/// A policy that selects a Pod, and what it says of one direction.
pub(super) struct Selecting<'a> {
    pub(super) policy: &'a Policy,
    pub(super) section: &'a Section,
    /// Whether it selects the Pod.
    pub(super) sure: Sure,
}

/// The policies that select `pod`, or may, and say something of `way`.
pub(super) fn selecting<'p>(
    policies: &'p Policies<'_>,
    way: TalkWay,
    pod: &'p PodParty,
) -> impl Iterator<Item = Selecting<'p>> {
    let view = View {
        cilium: policies.cilium,
        me: pod,
        service: None,
    };
    policies.list.iter().filter_map(move |policy| {
        let section = policy.section(way);
        if !section.isolates && section.rules.is_empty() {
            return None;
        }
        // The Pod is read by its labels, whatever its network is.
        let own = PodParty {
            host_network: false,
            ..pod.clone()
        };
        let party = Party::Pod(Box::new(own));
        let sure = check_peer(&policy.selects, policy.namespace(), &party, view).0;
        (sure != Sure::No).then_some(Selecting {
            policy,
            section,
            sure,
        })
    })
}

/// Whether one of them closes the direction.
pub(super) fn isolated(selecting: &[Selecting<'_>]) -> Sure {
    let isolating = selecting.iter().filter(|one| one.section.isolates);
    isolating.map(|one| one.sure).max().unwrap_or(Sure::No)
}

/// The keys of the policies, each once: one of Cilium can hold several.
pub(super) fn keys(selecting: &[Selecting<'_>]) -> Vec<ObjectKey> {
    let mut keys: Vec<ObjectKey> = Vec::new();
    for one in selecting {
        if !keys.contains(&one.policy.key) {
            keys.push(one.policy.key.clone());
        }
    }
    keys
}

/// Whether some rule for `way` lets out to anybody on `asked`.
pub(super) fn opens_to_anybody(policies: &Policies<'_>, pod: &PodParty, asked: TalkPort) -> bool {
    let asked = PortSet::one(asked);
    let nowhere = Party::Address([0, 0, 0, 0].into());
    selecting(policies, TalkWay::Out, pod).any(|one| {
        let opening = one.section.rules.iter().filter(|rule| !rule.denies);
        opening
            .filter(|rule| rule.peers != [Peer::Nobody])
            .any(|rule| {
                // A name cannot be told without the Pod that has it.
                let named = rule
                    .ports
                    .iter()
                    .any(|port| matches!(port.port, PortRef::Named(_)));
                named || !opened(rule, &nowhere).maybe.and(&asked).is_empty()
            })
    })
}

/// Whether nothing closes what goes between a Pod and its own Node.
fn is_always_open(way: TalkWay, view: View<'_>, other: &Party) -> bool {
    match other {
        // Cilium leaves only what comes from the Node open.
        Party::Address(address) => {
            view.me.node_addresses.contains(address) && (!view.cilium || way == TalkWay::In)
        }
        Party::Pod(_) => {
            view.cilium && way == TalkWay::In && is_on_my_node(view.me, other) == Sure::Yes
        }
    }
}

fn is_same_pod(pod: &PodParty, other: &Party) -> bool {
    match other {
        Party::Pod(other) => {
            pod.name.is_some() && pod.name == other.name && pod.namespace == other.namespace
        }
        Party::Address(_) => false,
    }
}

/// Whether `other` is on the network of the Node of `me`.
fn is_on_my_node(me: &PodParty, other: &Party) -> Sure {
    match other {
        Party::Pod(other) if other.host_network => match (&me.node, &other.node) {
            (Some(own), Some(node)) => (own == node).into(),
            _ => Sure::Unknown,
        },
        Party::Pod(_) => Sure::No,
        Party::Address(address) => me.node_addresses.contains(address).into(),
    }
}

fn close(
    way: TalkWay,
    why: HalfWhy,
    open: Between,
    mut rules: Vec<TalkRule>,
    asked: &Asked,
) -> Judged {
    let asked = &asked.ports;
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
            filters: false,
            invalid: Vec::new(),
            others: Vec::new(),
        },
        yes: open.yes,
        maybe: open.maybe,
    }
}

/// The rules that refuse, then those that let through, then those that may, then the nearest
/// ones. A refusal about others comes last.
fn rank(rule: &TalkRule) -> (u8, usize) {
    let missing = rule.checks.iter().filter(|check| check.passes == Sure::No);
    match (rule.passes, rule.denies, &rule.peer) {
        (Sure::Yes, true, _) => (0, 0),
        (Sure::Yes, false, _) => (1, 0),
        (Sure::Unknown, _, _) => (2, 0),
        (Sure::No, false, TalkPeer::Nobody) => (4, 0),
        (Sure::No, false, _) => (3, missing.count()),
        (Sure::No, true, _) => (5, 0),
    }
}

/// The line of a policy without a rule.
pub(super) fn nobody(policy: &Policy) -> TalkRule {
    TalkRule {
        policy: policy.key.clone(),
        peer: TalkPeer::Nobody,
        ports: Vec::new(),
        denies: false,
        filters: false,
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
        denies: rule.denies,
        filters: rule.filters,
        passes,
        near: passes == Sure::No && !rule.denies && missing.count() == 1,
        checks,
        now: None,
    }
}

// ------------------------------------------------------------------ whom a rule lets through

/// Whether `peer`, of a policy of `namespace`, is `other`; and line by line.
pub(super) fn check_peer(
    peer: &Peer,
    namespace: &str,
    other: &Party,
    view: View<'_>,
) -> (Sure, Vec<TalkCheck>) {
    let one = |check: TalkCheck| (check.passes, vec![check]);
    match (peer, other) {
        (Peer::Everybody, _) => (Sure::Yes, Vec::new()),
        (Peer::Nobody, _) => (Sure::No, Vec::new()),
        (Peer::Unreadable, _) => (Sure::Unknown, Vec::new()),
        (Peer::Block(block), _) => one(check_block(block, other, view)),
        (Peer::Entities(names), _) => {
            let who = Who::of(other, view);
            let covers = names.iter().map(|name| who.is(name)).max();
            one(plain_check(
                CheckWhat::Entity,
                names.join(", "),
                Some(who.text().to_string()),
                covers.unwrap_or(Sure::No),
            ))
        }
        (Peer::Names(names), _) => {
            // Only what the DNS answers for a name outside counts: never a Pod or a Node.
            let passes = match Who::of(other, view) {
                Who::Outside { .. } => Sure::Unknown,
                _ => Sure::No,
            };
            one(plain_check(CheckWhat::Name, names.join(", "), None, passes))
        }
        (Peer::Services(services), _) => {
            let asked = view.service;
            let is_asked = services.iter().any(|(namespace, name)| {
                asked.is_some_and(|key| {
                    key.namespace == *namespace && Some(key.name.as_str()) == name.as_deref()
                })
            });
            let texts: Vec<String> = services.iter().map(service_text).collect();
            let found =
                asked.map(|key| service_text(&(key.namespace.clone(), Some(key.name.clone()))));
            let passes = if is_asked { Sure::Yes } else { Sure::Unknown };
            one(plain_check(
                CheckWhat::Service,
                texts.join(", "),
                found,
                passes,
            ))
        }
        (Peer::Elsewhere(text), _) => {
            let who = Who::of(other, view);
            let passes = match who {
                Who::Pod => Sure::No,
                _ => Sure::Unknown,
            };
            let found = Some(who.text().to_string());
            one(plain_check(CheckWhat::Entity, text.clone(), found, passes))
        }
        (Peer::Pods { labels, .. }, Party::Address(address)) => one(plain_check(
            CheckWhat::Pods,
            labels
                .as_ref()
                .map(|labels| clean(&labels.display()))
                .unwrap_or_default(),
            Some(address.to_string()),
            Sure::No,
        )),
        (Peer::Pods { labels, namespaces }, Party::Pod(pod)) => {
            let mut checks = check_namespace(namespaces.as_ref(), namespace, pod);
            let terms = labels.iter().flat_map(Selector::terms);
            checks.extend(terms.map(|(key, term)| check_label(key, &term, pod, view.cilium)));
            let mut passes = least(&checks);
            // The rules see it as a Pod or as its Node: it depends on the plugin.
            if pod.host_network && passes != Sure::No {
                passes = if view.cilium { Sure::No } else { Sure::Unknown };
                checks.push(TalkCheck {
                    hint: Some(CheckHint::HostNetwork),
                    ..plain_check(CheckWhat::Pods, String::new(), None, passes)
                });
            }
            (passes, checks)
        }
    }
}

fn plain_check(what: CheckWhat, wanted: String, found: Option<String>, passes: Sure) -> TalkCheck {
    TalkCheck {
        what,
        wanted,
        found,
        passes,
        hint: None,
    }
}

/// What an end is for Cilium, which has a name for each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Who {
    Pod,
    /// The Node of the Pod whose rules they are, or a Pod on its network.
    MyNode,
    /// Another Node, or a Pod on its network.
    OtherNode,
    /// One of the two.
    SomeNode,
    Outside {
        v4: bool,
    },
}

impl Who {
    fn of(other: &Party, view: View<'_>) -> Who {
        match (other, is_on_my_node(view.me, other)) {
            (Party::Pod(pod), _) if !pod.host_network => Who::Pod,
            (_, Sure::Yes) => Who::MyNode,
            (_, Sure::Unknown) => Who::SomeNode,
            (Party::Pod(_), Sure::No) => Who::OtherNode,
            (Party::Address(address), Sure::No) => Who::Outside {
                v4: address.is_ipv4(),
            },
        }
    }

    fn text(self) -> &'static str {
        match self {
            Who::Pod => "cluster",
            Who::MyNode => "host",
            Who::OtherNode => "remote-node",
            Who::SomeNode => "host, remote-node",
            Who::Outside { .. } => "world",
        }
    }

    /// Whether the entity `name` holds it.
    fn is(self, name: &str) -> Sure {
        match (name, self) {
            ("all", _) => Sure::Yes,
            ("cluster" | "cluster-mesh", _) => (!matches!(self, Who::Outside { .. })).into(),
            ("host" | "remote-node", Who::SomeNode) => Sure::Unknown,
            ("host", _) => (self == Who::MyNode).into(),
            ("remote-node", _) => (self == Who::OtherNode).into(),
            ("world", _) => matches!(self, Who::Outside { .. }).into(),
            ("world-ipv4", _) => (self == Who::Outside { v4: true }).into(),
            ("world-ipv6", _) => (self == Who::Outside { v4: false }).into(),
            // The API server is on a Node, or outside.
            ("kube-apiserver", _) if self != Who::Pod => Sure::Unknown,
            ("kube-apiserver" | "ingress" | "init" | "health" | "unmanaged" | "none", _) => {
                Sure::No
            }
            _ => Sure::Unknown,
        }
    }
}

fn check_block(block: &Block, other: &Party, view: View<'_>) -> TalkCheck {
    let pod = match other {
        Party::Address(address) => {
            let hint = (view.cilium && is_on_my_node(view.me, other) == Sure::Yes)
                .then_some(CheckHint::BlockNotPods);
            let passes = hint.is_none() && block.holds(*address);
            return block_check(block, address.to_string(), passes.into(), hint);
        }
        Party::Pod(pod) => pod,
    };
    let held = pod.addresses.iter().any(|address| block.holds(*address));
    let may = held || pod.addresses.is_empty();
    let (passes, hint) = match (view.cilium, may) {
        (true, _) => (Sure::No, may.then_some(CheckHint::BlockNotPods)),
        (false, true) if pod.host_network => (Sure::Unknown, Some(CheckHint::HostNetwork)),
        (false, true) => (Sure::Unknown, Some(CheckHint::BlockOfPods)),
        (false, false) => (Sure::No, None),
    };
    let found: Vec<String> = pod.addresses.iter().map(IpAddr::to_string).collect();
    block_check(block, found.join(", "), passes, hint)
}

/// The line of one term about the labels of `pod`.
fn check_label(key: &str, term: &Selector, pod: &PodParty, cilium: bool) -> TalkCheck {
    let wanted = clean(&term.display());
    let own = pod.labels.get(key).map(String::as_str);
    let value = match key {
        CLUSTER if cilium => return plain_check(CheckWhat::Label, wanted, None, Sure::Unknown),
        SERVICE_ACCOUNT if cilium => pod.service_account.as_deref(),
        _ if cilium && is_ignored(key) => None,
        _ => own,
    };
    let is_dropped = own.is_some() && value.is_none();
    TalkCheck {
        hint: is_dropped.then_some(CheckHint::IgnoredLabel),
        ..plain_check(
            CheckWhat::Label,
            wanted,
            value.or(own).map(|value| label_text(key, value)),
            term.matches(|_| value).into(),
        )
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
    let mut open = Between::sure(PortSet::none());
    // Without one of the three protocols, it is about nothing a question asks.
    for protocol in &entry.protocols {
        let ports = match &entry.port {
            PortRef::All => PortSet::all_of(*protocol),
            PortRef::Range(first, last) => PortSet::range(*first, *last, *protocol),
            PortRef::Unreadable => {
                open.maybe = open.maybe.or(&PortSet::all_of(*protocol));
                continue;
            }
            PortRef::Named(name) => named(name, *protocol, target)
                .fold(PortSet::none(), |ports, declared| {
                    ports.or(&PortSet::one(declared.port))
                }),
        };
        open.add(&Between::sure(ports), Sure::Yes);
    }
    open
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
    let no_such_name = rule.ports.iter().any(|entry| match &entry.port {
        PortRef::Named(name) => entry
            .protocols
            .iter()
            .all(|protocol| named(name, *protocol, target).next().is_none()),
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
