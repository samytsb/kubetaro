//! A NetworkPolicy as the API server gives it, read with its defaults. Pure.
//!
//! What is left out counts: no `podSelector` is every Pod of the namespace, no `from` is
//! everybody, no `ports` is every port, no rule is nobody. The policies of Cilium are read
//! into the same form by [`super::cilium`].

use std::net::IpAddr;

use kd_api::talk::{TalkNamespaces, TalkPeer, TalkProtocol, TalkWay, network_policies};
use kd_api::text::display_safe;
use kd_api::{Kind, ObjectKey};
use serde_json::Value;

use super::ports::range_text;
use crate::kinds::Selector;

/// The label every namespace has: its name.
pub(super) const NAMESPACE_NAME: &str = "kubernetes.io/metadata.name";

/// `text` without what must not be drawn.
pub(super) fn clean(text: &str) -> String {
    display_safe(text).into_owned()
}

/// A NetworkPolicy.
#[derive(Debug, Clone, PartialEq)]
pub struct Policy {
    /// Its key.
    pub(super) key: ObjectKey,
    /// The Pods it selects, always a [`Peer::Pods`].
    pub(super) selects: Peer,
    /// What it says of what comes in.
    pub(super) ingress: Section,
    /// What it says of what goes out.
    pub(super) egress: Section,
}

/// What a policy says of one direction.
#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct Section {
    /// It closes the direction for the Pods it selects, but for what a rule opens.
    pub(super) isolates: bool,
    pub(super) rules: Vec<Rule>,
}

/// One `ingress` or `egress` entry.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Rule {
    /// Whom it is about: one is enough. Never empty: without `from` or `to` it is
    /// [`Peer::Everybody`].
    pub(super) peers: Vec<Peer>,
    /// The ports; empty: all of them.
    pub(super) ports: Vec<PortRule>,
    /// It refuses, whatever another rule opens (Cilium).
    pub(super) denies: bool,
    /// It lets some requests through only: it looks into them (Cilium).
    pub(super) filters: bool,
}

/// One entry of `from` or `to`.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Peer {
    Everybody,
    Pods {
        /// `None`: all the Pods.
        labels: Option<Selector>,
        /// `None`: the namespace of the policy.
        namespaces: Option<Selector>,
    },
    Block(Block),
    /// Nobody: the rule names no one (Cilium).
    Nobody,
    /// Kinds of ends (`world`, `host`), by their name (Cilium).
    Entities(Vec<String>),
    /// Names of the DNS (Cilium).
    Names(Vec<String>),
    /// Services: their namespace and name; without a name, those some labels pick (Cilium).
    Services(Vec<(Option<String>, Option<String>)>),
    /// Something that is never a Pod and that the app does not read: Nodes picked by their
    /// labels, a list of ranges kept elsewhere (Cilium).
    Elsewhere(String),
    /// An entry no API server takes, or a field newer than this code.
    Unreadable,
}

/// An `ipBlock`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Block {
    pub(super) cidr: Cidr,
    pub(super) except: Vec<Cidr>,
}

/// A range of addresses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Cidr {
    pub(super) text: String,
    network: IpAddr,
    bits: u32,
}

/// One entry of `ports`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PortRule {
    /// Empty: one this code does not know, or one without ports.
    pub(super) protocols: Vec<TalkProtocol>,
    pub(super) port: PortRef,
    /// As the policy writes it.
    pub(super) text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum PortRef {
    /// Every port of the protocol.
    All,
    Range(u16, u16),
    /// The port of the Pod that has this name.
    Named(String),
    /// Not a port.
    Unreadable,
}

impl Policy {
    /// The policy `object` holds; `None` when it has no name.
    pub fn read(object: &Value) -> Option<Policy> {
        let name = object.pointer("/metadata/name")?.as_str()?;
        let namespace = object.pointer("/metadata/namespace")?.as_str()?;
        let spec = object.get("spec");
        let field = |name: &str| spec.and_then(|spec| spec.get(name));
        let entries = |name: &str| field(name).and_then(Value::as_array).map(Vec::as_slice);
        let types: Vec<&str> = entries("policyTypes")
            .unwrap_or_default()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        // The API server fills `policyTypes` in when the object is written, with this rule.
        let (ingress, egress) = if types.is_empty() {
            (
                true,
                entries("egress").is_some_and(|rules| !rules.is_empty()),
            )
        } else {
            (types.contains(&"Ingress"), types.contains(&"Egress"))
        };
        let section = |isolates: bool, name: &str, peers: &str| {
            let rules = entries(name).filter(|_| isolates).unwrap_or_default();
            Section {
                isolates,
                rules: rules.iter().map(|rule| Rule::read(rule, peers)).collect(),
            }
        };
        Some(Policy {
            key: ObjectKey::namespaced(Kind::Resource(network_policies()), namespace, name),
            selects: Peer::Pods {
                labels: Some(Selector::from_label_selector(field("podSelector"))),
                namespaces: None,
            },
            ingress: section(ingress, "ingress", "from"),
            egress: section(egress, "egress", "to"),
        })
    }

    /// What it says of `way`.
    pub(super) fn section(&self, way: TalkWay) -> &Section {
        match way {
            TalkWay::In => &self.ingress,
            TalkWay::Out => &self.egress,
        }
    }

    /// Its namespace; empty for a policy of the whole cluster.
    pub(super) fn namespace(&self) -> &str {
        self.key.namespace.as_deref().unwrap_or_default()
    }
}

impl Rule {
    fn read(rule: &Value, peers: &str) -> Rule {
        let entries = |name: &str| {
            let entries = rule.get(name).and_then(Value::as_array);
            entries.map(Vec::as_slice).unwrap_or_default()
        };
        let mut peers: Vec<Peer> = entries(peers).iter().map(Peer::read).collect();
        if peers.is_empty() {
            peers.push(Peer::Everybody);
        }
        Rule {
            peers,
            ports: entries("ports").iter().map(PortRule::read).collect(),
            denies: false,
            filters: false,
        }
    }
}

impl Peer {
    fn read(peer: &Value) -> Peer {
        let field = |name: &str| peer.get(name).filter(|value| !value.is_null());
        let selector =
            |name: &str| field(name).map(|value| Selector::from_label_selector(Some(value)));
        let (labels, namespaces) = (selector("podSelector"), selector("namespaceSelector"));
        match field("ipBlock") {
            Some(block) if labels.is_none() && namespaces.is_none() => {
                Block::read(block).map_or(Peer::Unreadable, Peer::Block)
            }
            None if labels.is_some() || namespaces.is_some() => Peer::Pods { labels, namespaces },
            _ => Peer::Unreadable,
        }
    }

    /// The entry in words, for a policy of `namespace`.
    pub(super) fn words(&self, namespace: &str) -> TalkPeer {
        match self {
            Peer::Everybody => TalkPeer::Everybody,
            Peer::Unreadable => TalkPeer::Unreadable,
            Peer::Nobody => TalkPeer::Nobody,
            Peer::Entities(names) => TalkPeer::Entities {
                names: names.clone(),
            },
            Peer::Names(names) => TalkPeer::Names {
                names: names.clone(),
            },
            Peer::Services(services) => TalkPeer::Services {
                names: services.iter().map(service_text).collect(),
            },
            Peer::Elsewhere(text) => TalkPeer::Elsewhere { text: text.clone() },
            Peer::Block(block) => TalkPeer::Block {
                cidr: block.cidr.text.clone(),
                except: block.except.iter().map(|cidr| cidr.text.clone()).collect(),
            },
            Peer::Pods { labels, namespaces } => TalkPeer::Pods {
                labels: labels.as_ref().map(term_texts).unwrap_or_default(),
                namespaces: match namespaces {
                    None => TalkNamespaces::Own {
                        name: clean(namespace),
                    },
                    Some(selector) if selector.is_empty() => TalkNamespaces::All,
                    Some(selector) => match selector.only_value(NAMESPACE_NAME) {
                        Some(name) => TalkNamespaces::Named { name: clean(name) },
                        None => TalkNamespaces::Labels {
                            labels: term_texts(selector),
                        },
                    },
                },
            },
        }
    }
}

/// `payments/api`, or `*` for Services picked by their labels.
pub(super) fn service_text((namespace, name): &(Option<String>, Option<String>)) -> String {
    let name = name.as_deref().unwrap_or("*");
    match namespace {
        Some(namespace) => format!("{namespace}/{name}"),
        None => name.to_string(),
    }
}

/// The terms of a selector, one text for each.
fn term_texts(selector: &Selector) -> Vec<String> {
    let terms = selector.terms();
    terms
        .iter()
        .map(|(_, term)| clean(&term.display()))
        .collect()
}

impl Block {
    fn read(block: &Value) -> Option<Block> {
        let cidr = Cidr::parse(block.get("cidr")?.as_str()?)?;
        let except = block.get("except").and_then(Value::as_array);
        let except: Option<Vec<Cidr>> = except
            .into_iter()
            .flatten()
            .map(|cidr| Cidr::parse(cidr.as_str()?))
            .collect();
        Some(Block {
            cidr,
            except: except?,
        })
    }

    /// Whether `address` is in the range and not taken out of it.
    pub(super) fn holds(&self, address: IpAddr) -> bool {
        self.cidr.holds(address) && !self.except.iter().any(|cidr| cidr.holds(address))
    }
}

/// The bits of an address, on the left of 128.
fn bits_of(address: IpAddr) -> u128 {
    match address {
        IpAddr::V4(address) => u128::from(address.to_bits()) << 96,
        IpAddr::V6(address) => address.to_bits(),
    }
}

impl Cidr {
    /// The range written `10.0.0.0/8` or `2001:db8::/32`.
    pub(super) fn parse(text: &str) -> Option<Cidr> {
        let (network, bits) = text.split_once('/')?;
        let network: IpAddr = network.parse().ok()?;
        let most = if network.is_ipv4() { 32 } else { 128 };
        let bits: u32 = bits.parse().ok().filter(|bits| *bits <= most)?;
        Some(Cidr {
            text: text.to_string(),
            network,
            bits,
        })
    }

    fn holds(&self, address: IpAddr) -> bool {
        if self.network.is_ipv4() != address.is_ipv4() {
            return false;
        }
        // Shifting by 128 is not defined: a range of 0 bits holds every address.
        let same = bits_of(self.network) ^ bits_of(address);
        self.bits == 0 || same >> (128 - self.bits) == 0
    }
}

impl PortRule {
    fn read(entry: &Value) -> PortRule {
        let written = entry.get("protocol").and_then(Value::as_str);
        let protocol = match written {
            None => Some(TalkProtocol::Tcp),
            Some(text) => TalkProtocol::parse(text),
        };
        let number = |value: &Value| {
            let number = value.as_u64().and_then(|number| u16::try_from(number).ok());
            number.filter(|number| *number > 0)
        };
        let field = |name: &str| entry.get(name).filter(|value| !value.is_null());
        let port = match (field("port"), field("endPort")) {
            (None, None) => PortRef::All,
            (Some(port), None) => match (number(port), port.as_str()) {
                (Some(port), _) => PortRef::Range(port, port),
                // `"8080"` is a name for Kubernetes, and no port may have it.
                (None, Some(name)) => PortRef::Named(clean(name)),
                (None, None) => PortRef::Unreadable,
            },
            (Some(first), Some(last)) => match (number(first), number(last)) {
                (Some(first), Some(last)) if first <= last => PortRef::Range(first, last),
                _ => PortRef::Unreadable,
            },
            (None, Some(_)) => PortRef::Unreadable,
        };
        let name = written.map_or_else(|| "TCP".to_string(), clean);
        let text = match (&port, protocol) {
            (PortRef::All, _) => name,
            (PortRef::Range(first, last), Some(protocol)) => range_text(*first, *last, protocol),
            (PortRef::Range(first, last), None) if first == last => format!("{first}/{name}"),
            (PortRef::Range(first, last), None) => format!("{first}-{last}/{name}"),
            (PortRef::Named(port), _) => format!("{port}/{name}"),
            (PortRef::Unreadable, _) => format!("?/{name}"),
        };
        PortRule {
            protocols: protocol.into_iter().collect(),
            port,
            text,
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn address(text: &str) -> IpAddr {
        text.parse().expect("an address")
    }

    fn holds(cidr: &str, text: &str) -> bool {
        Cidr::parse(cidr).expect("a range").holds(address(text))
    }

    #[test]
    fn a_range_of_addresses() {
        assert!(holds("10.0.0.0/8", "10.255.1.2"));
        assert!(!holds("10.0.0.0/8", "11.0.0.1"));
        // The bits after the length do not count.
        assert!(holds("10.1.2.3/16", "10.1.200.4"));
        assert!(holds("192.168.1.128/25", "192.168.1.128"));
        assert!(!holds("192.168.1.128/25", "192.168.1.127"));
        assert!(holds("1.2.3.4/32", "1.2.3.4"));
        assert!(!holds("1.2.3.4/32", "1.2.3.5"));
        assert!(holds("0.0.0.0/0", "8.8.8.8"));
        assert!(!holds("0.0.0.0/0", "2001:db8::1"));
        assert!(holds("::/0", "2001:db8::1"));
        assert!(holds("2001:db8::/32", "2001:db8:ffff::1"));
        assert!(!holds("2001:db8::/32", "2001:db9::1"));
        for wrong in ["10.0.0.0", "10.0.0.0/33", "10.0.0/8", "::/129", "x/8"] {
            assert_eq!(Cidr::parse(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn the_ports_as_they_are_written() {
        let read = |entry: Value| {
            let port = PortRule::read(&entry);
            (port.text, port.port)
        };
        for (entry, text, port) in [
            (json!({}), "TCP", PortRef::All),
            (json!({"protocol": "UDP"}), "UDP", PortRef::All),
            (json!({"port": 80}), "80/TCP", PortRef::Range(80, 80)),
            (
                json!({"port": 80, "endPort": 90, "protocol": "SCTP"}),
                "80-90/SCTP",
                PortRef::Range(80, 90),
            ),
            (
                json!({"port": "http"}),
                "http/TCP",
                PortRef::Named("http".to_string()),
            ),
            (
                json!({"port": 90, "endPort": 80}),
                "?/TCP",
                PortRef::Unreadable,
            ),
            (
                json!({"port": "http", "endPort": 80}),
                "?/TCP",
                PortRef::Unreadable,
            ),
            (json!({"endPort": 80}), "?/TCP", PortRef::Unreadable),
            (json!({"port": 0}), "?/TCP", PortRef::Unreadable),
        ] {
            assert_eq!(read(entry.clone()), (text.to_string(), port), "{entry}");
        }
        let ping = PortRule::read(&json!({"protocol": "ICMP"}));
        assert!(ping.protocols.is_empty());
    }
}
