//! The routes and the certificates of an Ingress. How they are named depends on both sides: a
//! host is another one in each environment, so it is in a name only when it tells two routes
//! apart.

use std::collections::BTreeSet;

use kd_api::compare::ComparedField as Field;
use serde_json::{Map, Value};

use super::facts::{About, Fact, Facts, Held, Named, Worth, add, clean, reference};
use super::reduce::{Reduced, list, map, text};

/// The routes of a host, in their order.
type Host = (String, Vec<Route>);

/// Where an Ingress sends a path.
#[derive(Debug, Clone, PartialEq)]
struct Route {
    path: String,
    /// How the path is read: one path can be there twice, `Exact` and `Prefix`.
    kind: String,
    to: Worth,
    /// The rest of it, by its path.
    rest: Held,
}

/// The rules and the certificates of an Ingress.
#[derive(Debug, Clone, Default)]
pub(super) struct Rules {
    hosts: Vec<Host>,
    /// The certificates by host. No Secret: the controller has its own.
    tls: Vec<(String, Option<String>)>,
}

impl Rules {
    /// Takes the rules and the certificates out of the `spec` of an Ingress.
    pub(super) fn take(facts: &Facts<'_>, spec: &mut Map<String, Value>) -> Rules {
        let hosts = list(spec.remove("rules")).into_iter().map(|mut rule| {
            let paths = list(map(rule.remove("http")).remove("paths"));
            let route = |mut own: Map<String, Value>| Route {
                path: text(own.remove("path")).unwrap_or_else(|| "/".to_string()),
                to: backend(own.remove("backend")),
                kind: text(own.get("pathType").cloned()).unwrap_or_default(),
                rest: facts.apart(Field::NetworkPath, own),
            };
            (
                every(rule.remove("host")),
                paths.into_iter().map(route).collect(),
            )
        });
        let hosts = hosts.collect();
        let mut tls = Vec::new();
        for mut own in list(spec.remove("tls")) {
            let secret = text(own.remove("secretName"));
            let names = match own.remove("hosts") {
                Some(Value::Array(names)) if !names.is_empty() => names,
                _ => vec![Value::Null],
            };
            tls.extend(
                names
                    .into_iter()
                    .map(|own| (every(Some(own)), secret.clone())),
            );
        }
        Rules { hosts, tls }
    }

    /// The objects they point to.
    pub(super) fn objects(&self) -> impl Iterator<Item = Named> {
        let secrets = self.tls.iter().filter_map(|(_, secret)| secret.clone());
        let secrets = secrets.map(|name| ("Secret".to_string(), name));
        let routes = self.hosts.iter().flat_map(|(_, routes)| routes);
        routes.flat_map(|own| own.to.objects()).chain(secrets)
    }

    /// Its hosts, once each.
    pub(super) fn names(&self) -> BTreeSet<&str> {
        self.hosts.iter().map(|(host, _)| host.as_str()).collect()
    }

    /// Every host has the same routes: they can be said once.
    fn alike(&self) -> bool {
        self.hosts.windows(2).all(|pair| pair[0].1 == pair[1].1)
    }

    /// The routes, named with their host or once for all the hosts.
    fn routes(&self, once: bool) -> Vec<(String, &Route)> {
        let hosts = self.hosts.iter().take(if once { 1 } else { usize::MAX });
        let named = |(host, routes): &'_ Host| -> Vec<String> {
            let host = if once { "" } else { host.as_str() };
            routes
                .iter()
                .map(|own| format!("{host}{}", own.path))
                .collect()
        };
        hosts
            .flat_map(|own| named(own).into_iter().zip(&own.1))
            .collect()
    }

    /// Its certificates cover its hosts, and nothing else.
    fn covered(&self) -> bool {
        let tls: BTreeSet<&str> = self.tls.iter().map(|(host, _)| host.as_str()).collect();
        tls.is_empty() || tls == self.names()
    }

    fn secrets(&self) -> BTreeSet<Option<&str>> {
        self.tls
            .iter()
            .map(|(_, secret)| secret.as_deref())
            .collect()
    }
}

/// A host; `*` for all of them.
fn every(host: Option<Value>) -> String {
    text(host).unwrap_or_else(|| "*".to_string())
}

/// `service:port`, or the kind and the name of another object.
pub(super) fn backend(value: Option<Value>) -> Worth {
    let mut own = map(value);
    let mut service = map(own.remove("service"));
    if let Some(name) = text(service.remove("name")) {
        let mut port = map(service.remove("port"));
        let port = port.remove("number").or_else(|| port.remove("name"));
        return reference("Service", name, port.map(|own| super::facts::compact(&own)));
    }
    let mut resource = map(own.remove("resource"));
    let kind = text(resource.remove("kind")).unwrap_or_default();
    let kind = match text(resource.remove("apiGroup")) {
        Some(group) => format!("{kind}.{group}"),
        None => kind,
    };
    let name = text(resource.remove("name")).unwrap_or_default();
    reference(&kind, name, None)
}

/// Names the routes and the certificates of two Ingresses that were paired.
pub(super) fn settle(left: &mut Reduced, right: &mut Reduced) {
    let rules = [&mut left.rules, &mut right.rules].map(std::mem::take);
    let once = rules.iter().all(Rules::alike);
    let routes = rules.each_ref().map(|own| own.routes(once));
    // A path one side has twice says how it is read, on both sides.
    let mut twice = BTreeSet::new();
    for routes in &routes {
        let mut seen = BTreeSet::new();
        for (name, _) in routes {
            if !seen.insert(name) {
                twice.insert(name.clone());
            }
        }
    }
    let certificates = certificates(&rules);
    let sides = [left, right].into_iter().zip(routes).zip(certificates);
    for ((side, routes), certificates) in sides {
        let mut put = |field: Field, name: Option<&str>, fact: Fact| {
            let about = About {
                field,
                container: None,
                name: name.map(clean),
            };
            add(&mut side.facts, about, fact);
        };
        for (name, route) in routes {
            let name = match twice.contains(&name) {
                true => format!("{name} ({})", route.kind),
                false => name,
            };
            put(Field::Route, Some(&name), Fact::new(route.to.clone()));
            for (about, fact) in &route.rest {
                let rest = about.name.as_deref().unwrap_or_default();
                put(about.field, Some(&format!("{name}.{rest}")), fact.clone());
            }
        }
        for (host, worth) in certificates {
            put(Field::Certificates, host.as_deref(), Fact::new(worth));
        }
    }
}

/// The certificates of each side, by host. When they cover all the hosts of both sides, they
/// are said without them.
fn certificates(rules: &[Rules; 2]) -> [Vec<(Option<String>, Worth)>; 2] {
    let worth = |secret: &Option<&str>| match secret {
        Some(name) => reference("Secret", (*name).to_string(), None),
        None => Worth::NoSecret,
    };
    let covered = rules.iter().all(Rules::covered);
    if covered && rules.iter().all(|own| own.secrets().len() <= 1) {
        return rules.each_ref().map(|own| {
            let secrets = own.secrets();
            secrets.iter().map(|own| (None, worth(own))).collect()
        });
    }
    let named = |own: &Rules| own.tls.iter().all(|(_, secret)| secret.is_some());
    // Which Secret is for which host cannot be told when the hosts are others.
    if covered && rules[0].names() != rules[1].names() && rules.iter().all(named) {
        return rules.each_ref().map(|own| {
            let secrets = own.secrets().into_iter().flatten();
            let secrets: Vec<Named> = secrets
                .map(|name| ("Secret".to_string(), name.to_string()))
                .collect();
            let some = (!secrets.is_empty()).then_some((None, Worth::References(secrets)));
            some.into_iter().collect()
        });
    }
    rules.each_ref().map(|own| {
        let by_host: BTreeSet<&(String, Option<String>)> = own.tls.iter().collect();
        let named = by_host.into_iter();
        let named = named.map(|(host, secret)| (Some(host.clone()), worth(&secret.as_deref())));
        named.collect()
    })
}
