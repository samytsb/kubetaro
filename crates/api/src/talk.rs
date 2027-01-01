//! The page "Who can talk to whom": what the NetworkPolicies of the cluster let through
//! between two Pods, and around one (E1 to E12 of `docs/behaviour.md`).
//!
//! # What the UI sends and receives
//!
//! - [`crate::Command::AskTalk`] asks a [`TalkQuery`]. The host reads the policies of the
//!   namespaces of the two ends, and answers with [`crate::Event::TalkUpdated`] (a
//!   [`TalkReport`]): once at once, with what it is doing, then with the answer.
//! - [`crate::Command::RefreshTalk`] reads them again.
//! - [`crate::Command::LeaveTalk`] stops the reading that runs: the page is closed.
//!
//! # What an answer is
//!
//! What the rules say, never what the network does: nothing is sent between the Pods. Labels,
//! ports and addresses are as Kubernetes writes them. An answer that something the app does
//! not read could change says so ([`TalkHalf::others`], [`TalkReport::gaps`]).

use serde::{Deserialize, Serialize};

use crate::key::ObjectKey;
use crate::resources::ResourceId;
use crate::resources::cert_manager::ChainRead;
use crate::time::UnixMillis;

/// Most rules of one half of an answer.
pub const TALK_MAX_RULES: usize = 100;

/// Most ends in [`TalkReport::choices`].
pub const TALK_MAX_CHOICES: usize = 5_000;

/// Most Pods of one end whose answer is compared with the one shown.
pub const TALK_MAX_PODS: usize = 50;

/// Most workloads a rule of the view of one end names.
pub const TALK_MAX_NAMES: usize = 3;

/// The kind NetworkPolicy.
pub fn network_policies() -> ResourceId {
    ResourceId::of("networking.k8s.io", "networkpolicies")
}

/// The kind CiliumNetworkPolicy.
pub fn cilium_policies() -> ResourceId {
    ResourceId::of("cilium.io", "ciliumnetworkpolicies")
}

/// The kind CiliumClusterwideNetworkPolicy.
pub fn cilium_cluster_policies() -> ResourceId {
    ResourceId::of("cilium.io", "ciliumclusterwidenetworkpolicies")
}

/// The protocols a NetworkPolicy knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum TalkProtocol {
    /// `TCP`, the one a port without a protocol has.
    Tcp,
    /// `UDP`.
    Udp,
    /// `SCTP`.
    Sctp,
}

impl TalkProtocol {
    /// All of them.
    pub const ALL: [TalkProtocol; 3] = [TalkProtocol::Tcp, TalkProtocol::Udp, TalkProtocol::Sctp];

    /// As Kubernetes writes it.
    pub fn as_str(self) -> &'static str {
        match self {
            TalkProtocol::Tcp => "TCP",
            TalkProtocol::Udp => "UDP",
            TalkProtocol::Sctp => "SCTP",
        }
    }

    /// The protocol Kubernetes writes `text`.
    pub fn parse(text: &str) -> Option<TalkProtocol> {
        TalkProtocol::ALL
            .into_iter()
            .find(|protocol| protocol.as_str().eq_ignore_ascii_case(text))
    }
}

/// One port.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TalkPort {
    /// Its number, 1 to 65535.
    pub number: u16,
    /// Its protocol.
    pub protocol: TalkProtocol,
}

impl TalkPort {
    /// The port written `8080`, `8080/TCP` or `53/udp`.
    pub fn parse(text: &str) -> Option<TalkPort> {
        let (number, protocol) = match text.trim().split_once('/') {
            Some((number, protocol)) => (number, TalkProtocol::parse(protocol.trim())?),
            None => (text.trim(), TalkProtocol::Tcp),
        };
        let number = number.trim().parse().ok().filter(|number| *number > 0)?;
        Some(TalkPort { number, protocol })
    }
}

impl std::fmt::Display for TalkPort {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}", self.number, self.protocol.as_str())
    }
}

/// One end of a question.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "end", rename_all = "snake_case")]
pub enum TalkEnd {
    /// A Pod, a workload, or a Service: the Pods behind it.
    Object {
        /// Its key.
        key: ObjectKey,
    },
    /// An address outside of the cluster.
    Address {
        /// The address.
        address: std::net::IpAddr,
    },
}

/// What is asked.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "query", rename_all = "snake_case")]
pub enum TalkQuery {
    /// Whether the first end can reach the second one. An end not picked yet is `None`: the
    /// report then has the choices only.
    Between {
        /// Who talks.
        from: Option<TalkEnd>,
        /// Who is talked to.
        to: Option<TalkEnd>,
        /// The port; `None`: every port. For a Service, one of its own ports.
        port: Option<TalkPort>,
    },
    /// Who may come in, and where it may go.
    Around {
        /// The Pod, the workload or the Service.
        who: Option<TalkEnd>,
    },
}

impl TalkQuery {
    /// The ends that are picked.
    pub fn ends(&self) -> impl Iterator<Item = &TalkEnd> {
        let (first, second) = match self {
            TalkQuery::Between { from, to, .. } => (from.as_ref(), to.as_ref()),
            TalkQuery::Around { who } => (who.as_ref(), None),
        };
        first.into_iter().chain(second)
    }

    /// Whether every end is picked.
    pub fn is_whole(&self) -> bool {
        match self {
            TalkQuery::Between { from, to, .. } => from.is_some() && to.is_some(),
            TalkQuery::Around { who } => who.is_some(),
        }
    }
}

/// Whether something is so. The order counts: of two that must both be, the smaller one is
/// the answer; of two that are enough each, the greater one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sure {
    /// No.
    No,
    /// It cannot be told.
    Unknown,
    /// Yes.
    Yes,
}

impl From<bool> for Sure {
    fn from(yes: bool) -> Self {
        if yes { Sure::Yes } else { Sure::No }
    }
}

/// What gets through, of the ports asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TalkPass {
    /// All of them.
    All,
    /// Some of them only.
    Some,
    /// None.
    Nothing,
    /// It cannot be told.
    Unknown,
}

/// The two directions of a Pod.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TalkWay {
    /// What comes in (ingress).
    In,
    /// What goes out (egress).
    Out,
}

/// Why a half says what it says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "why", rename_all = "snake_case")]
pub enum HalfWhy {
    /// No NetworkPolicy selects the Pods for this direction: everything passes.
    NoPolicy,
    /// What the rules say.
    Rules,
    /// Both ends are the same Pod: it always reaches itself.
    Itself,
    /// The end is an address: no policy selects it.
    Address,
    /// The Pods are on the network of their Node: most plugins then ignore the policies.
    HostNetwork,
    /// The other end is on the Node of the Pod, which is always let through.
    ItsNode,
    /// The policies of the namespace could not be read.
    Unread {
        /// How the reading ended.
        read: ChainRead,
    },
}

/// Whom an entry of a rule lets through.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "peer", rename_all = "snake_case")]
pub enum TalkPeer {
    /// Nobody: the policy has no rule.
    Nobody,
    /// Everybody, in the cluster and outside.
    Everybody,
    /// Pods.
    Pods {
        /// The terms their labels meet (`app=web`); empty: all the Pods.
        labels: Vec<String>,
        /// The namespaces they are in.
        namespaces: TalkNamespaces,
    },
    /// Addresses.
    Block {
        /// The range (`10.0.0.0/8`).
        cidr: String,
        /// What is taken out of it.
        except: Vec<String>,
    },
    /// Kinds of ends Cilium has a name for.
    Entities {
        /// `world`, `cluster`, `host`...
        names: Vec<String>,
    },
    /// Names of the DNS (Cilium).
    Names {
        /// `api.example.com`, `*.example.com`.
        names: Vec<String>,
    },
    /// The Pods behind Services (Cilium).
    Services {
        /// `payments/api`; `*` for those picked by their labels.
        names: Vec<String>,
    },
    /// Something the app does not read and that is never a Pod: Nodes picked by their labels, a
    /// list of ranges kept elsewhere (Cilium).
    Elsewhere {
        /// As the policy names it.
        text: String,
    },
    /// An entry the app cannot read.
    Unreadable,
}

/// The namespaces a rule looks for Pods in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "namespaces", rename_all = "snake_case")]
pub enum TalkNamespaces {
    /// The one of the policy, as the rule names none.
    Own {
        /// Its name.
        name: String,
    },
    /// One, by its name.
    Named {
        /// Its name.
        name: String,
    },
    /// Those whose labels meet these terms.
    Labels {
        /// The terms.
        labels: Vec<String>,
    },
    /// All of them.
    All,
}

/// What one line of a rule looks at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckWhat {
    /// The name of the namespace.
    Namespace,
    /// A label of the namespace.
    NamespaceLabel,
    /// A label of the Pod.
    Label,
    /// The address.
    Address,
    /// The rule wants Pods, and the other end is an address.
    Pods,
    /// The port.
    Port,
    /// What kind of end it is (`world`, `host`), for Cilium.
    Entity,
    /// Its name in the DNS, for Cilium.
    Name,
    /// The Service in front of it, for Cilium.
    Service,
}

/// What the reader should know of one line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "hint", rename_all = "snake_case")]
pub enum CheckHint {
    /// The rule names no namespace: it looks in the one of its policy only.
    OwnNamespaceOnly,
    /// The range holds the address of a Pod: some plugins count it, others do not.
    BlockOfPods,
    /// The rule names a port of the Service; the policies look at the one of the Pod.
    ServicePort {
        /// The port of the Service.
        service: u16,
        /// The port of the Pod behind it.
        pod: u16,
    },
    /// The Pod does not declare this port. The policies do not need it to.
    NotDeclared,
    /// No port of the Pod has this name.
    NoSuchName,
    /// The other end is on the network of its Node: it may not count as a Pod, and never does
    /// with Cilium.
    HostNetwork,
    /// With Cilium, a range of addresses never means a Pod or a Node.
    BlockNotPods,
    /// Cilium does not keep this label of a Pod, unless it is set to.
    IgnoredLabel,
}

/// One line of a rule: what it asks for, and what the other end has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TalkCheck {
    /// What is looked at.
    pub what: CheckWhat,
    /// What the rule asks for.
    pub wanted: String,
    /// What the other end has; `None`: nothing, or it is not known.
    pub found: Option<String>,
    /// Whether it fits.
    pub passes: Sure,
    /// What the reader should know.
    pub hint: Option<CheckHint>,
}

/// The Pods a rule lets through now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "now", rename_all = "snake_case")]
pub enum TalkNow {
    /// These ones; none when `pods` is 0.
    Pods {
        /// The first workloads.
        names: Vec<String>,
        /// The workloads not named.
        more: u32,
        /// All their Pods.
        pods: u32,
    },
    /// Addresses.
    Outside,
    /// Not known: the labels of the namespaces are not read, or not all the Pods are.
    Unknown,
}

/// One entry of one rule: whom it lets through, on which ports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TalkRule {
    /// The policy it is in.
    pub policy: ObjectKey,
    /// Whom it lets through.
    pub peer: TalkPeer,
    /// The ports as the policy writes them (`8080/TCP`, `http/TCP`, `UDP` for all of a
    /// protocol); empty: every port.
    pub ports: Vec<String>,
    /// It refuses, whatever another rule opens (Cilium).
    pub denies: bool,
    /// It looks into the requests, and lets some of them through only (Cilium).
    pub filters: bool,
    /// Whether it is about the other end, on some port asked for: it lets it through, or
    /// refuses it.
    pub passes: Sure,
    /// Only one line of [`TalkRule::checks`] does not fit.
    pub near: bool,
    /// Line by line, for a question between two ends.
    pub checks: Vec<TalkCheck>,
    /// Who it lets through now, for the view of one end.
    pub now: Option<TalkNow>,
}

/// Policies of another kind: they can change the answer, and the app does not read them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TalkOther {
    /// Their kind (`AdminNetworkPolicy`).
    pub kind: String,
    /// Its API group: more than one kind is called `NetworkPolicy`.
    pub group: String,
    /// The namespace they are in; `None`: they count for the whole cluster.
    pub namespace: Option<String>,
    /// How many.
    pub count: u32,
    /// There are more than that.
    pub more: bool,
}

/// One half of an answer: what one end lets in or out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TalkHalf {
    /// The direction.
    pub way: TalkWay,
    /// What the NetworkPolicies let through.
    pub passes: TalkPass,
    /// Why.
    pub why: HalfWhy,
    /// The ports open for sure, when they are only some.
    pub open: Vec<String>,
    /// The policies that select the Pods for this direction.
    pub policies: Vec<ObjectKey>,
    /// Their rules: those that let through, then the nearest ones.
    pub rules: Vec<TalkRule>,
    /// The rules not given.
    pub more_rules: u32,
    /// All that opens looks into the requests: some of them only pass.
    pub filters: bool,
    /// The policies Cilium refused as not valid: they do not count.
    pub invalid: Vec<ObjectKey>,
    /// The policies of another kind that can change this half.
    pub others: Vec<TalkOther>,
}

/// How much is known of one end.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum SideState {
    /// Its Pods, or the Pods it would make.
    Known,
    /// It does not exist.
    Gone,
    /// The Pod has ended: it has no network any more.
    Ended,
    /// There is no Pod behind it.
    NoPods,
    /// It could not be read, or its Pods were not: nothing says that there is none.
    Unread {
        /// How the reading ended.
        read: ChainRead,
    },
}

/// A port of an end.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TalkSidePort {
    /// Its name.
    pub name: Option<String>,
    /// The port: the one of the Service for a Service.
    pub port: TalkPort,
    /// For a Service, the port of the Pod behind it; `None` when no Pod has it.
    pub pod: Option<u16>,
}

/// One end, as it was judged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TalkSide {
    /// The end.
    pub end: TalkEnd,
    /// How much is known of it.
    pub state: SideState,
    /// Its running Pods.
    pub pods: u32,
    /// The Pod whose labels were read; `None`: those of the template were.
    pub judged: Option<String>,
    /// The Pods for which the answer is another one.
    pub differ: Vec<String>,
    /// Its Pods are on the network of their Node.
    pub host_network: bool,
    /// The ports it declares.
    pub ports: Vec<TalkSidePort>,
}

/// Whether the Pods can ask the DNS of the cluster.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "dns", rename_all = "snake_case")]
pub enum TalkDns {
    /// The policies let them.
    Open,
    /// No rule lets them reach it on its port.
    Closed {
        /// The workload that answers (`coredns`), when it is seen.
        server: Option<String>,
    },
    /// It cannot be told.
    Unknown,
}

/// The answer to a [`TalkQuery::Between`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TalkBetween {
    /// Who talks.
    pub from: TalkSide,
    /// Who is talked to.
    pub to: TalkSide,
    /// The port of the Pod the question is about, when it is asked by the one of its Service.
    pub pod_port: Option<TalkPort>,
    /// What the NetworkPolicies let through, both halves together.
    pub passes: TalkPass,
    /// The ports open for sure, when they are only some.
    pub open: Vec<String>,
    /// What the first end may send.
    pub out: TalkHalf,
    /// What the second end takes in.
    pub into: TalkHalf,
    /// Whether the first end can ask the DNS of the cluster.
    pub dns: TalkDns,
}

/// The answer to a [`TalkQuery::Around`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TalkAround {
    /// The end.
    pub who: TalkSide,
    /// Who may come in.
    pub into: TalkHalf,
    /// Where it may go.
    pub out: TalkHalf,
    /// Whether it can ask the DNS of the cluster.
    pub dns: TalkDns,
}

/// An answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "answer", rename_all = "snake_case")]
pub enum TalkAnswer {
    /// To [`TalkQuery::Between`].
    Between(Box<TalkBetween>),
    /// To [`TalkQuery::Around`].
    Around(Box<TalkAround>),
}

/// Something that was not read whole.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TalkGap {
    /// What was asked for (`networkpolicies.networking.k8s.io`).
    pub resource: String,
    /// Where; `None`: in the whole cluster, or for a kind without a namespace.
    pub namespace: Option<String>,
    /// How the reading ended; [`ChainRead::Listed`]: only its first objects were read.
    pub read: ChainRead,
}

/// What applies the policies of the cluster, from the DaemonSets its Pods show.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TalkEnforcer {
    /// The DaemonSet (`calico-node`).
    pub name: String,
    /// Whether it applies the NetworkPolicies; [`Sure::Unknown`]: it depends on its settings.
    pub enforces: Sure,
}

/// What the page shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TalkReport {
    /// The question.
    pub query: TalkQuery,
    /// A reading runs.
    pub reading: bool,
    /// When the policies were read.
    pub read_at: Option<UnixMillis>,
    /// Nothing could be: `read_at` is when it was asked for.
    pub nothing_read: bool,
    /// The workloads and the Pods without one that can be picked, by namespace and name.
    pub choices: Vec<ObjectKey>,
    /// The answer; `None` while an end is not picked or nothing is read.
    pub answer: Option<TalkAnswer>,
    /// What was not read whole.
    pub gaps: Vec<TalkGap>,
    /// The app does not know which kinds the cluster serves: it holds policies of another
    /// kind, perhaps.
    pub kinds_unknown: bool,
    /// What applies the policies; `None`: nothing the app knows was seen.
    pub enforcer: Option<TalkEnforcer>,
    /// Cilium applies them: its own policies count too, and the rules are read as it does.
    pub cilium: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_port_is_read_as_the_user_types_it() {
        let port = |number, protocol| Some(TalkPort { number, protocol });
        assert_eq!(TalkPort::parse(" 8080 "), port(8080, TalkProtocol::Tcp));
        assert_eq!(TalkPort::parse("53/udp"), port(53, TalkProtocol::Udp));
        assert_eq!(TalkPort::parse("9 / SCTP"), port(9, TalkProtocol::Sctp));
        for wrong in ["", "0", "65536", "http", "80/ICMP", "80/", "-1"] {
            assert_eq!(TalkPort::parse(wrong), None, "{wrong}");
        }
        assert_eq!(
            port(53, TalkProtocol::Udp).map(|port| port.to_string()),
            Some("53/UDP".to_string()),
        );
    }

    #[test]
    fn the_surest_of_two() {
        assert_eq!(Sure::Yes.min(Sure::Unknown), Sure::Unknown);
        assert_eq!(Sure::No.min(Sure::Unknown), Sure::No);
        assert_eq!(Sure::No.max(Sure::Unknown), Sure::Unknown);
    }
}
